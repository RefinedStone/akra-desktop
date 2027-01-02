//! Runs the search model of #4664 on this computer: `intfloat/multilingual-e5-small` (MIT) in the int8 file of
//! `Xenova/multilingual-e5-small`. Nothing goes to the network here. Without the model folder there is no vector, and the
//! letters alone answer.
//!
//! The weights of this file have 7 bits. In a file with 8 bits the sums of an x86 processor without VNNI overflow: its
//! vectors were different, and it found 52 of the 72 judged answers in place of 57.
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, ensure};
use rten::{Model, RunOptions, ThreadPool};
use rten_tensor::NdTensor;
use rten_tensor::prelude::*;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::application::port::outbound::text_embedder_port::TextEmbedderPort;

mod tokens;
use tokens::Tokenizer;

/// The only place that names the model. Desktop downloads these files, and only these bytes are used here.
const RELEASE: &str = include_str!("../../../../../assets/search-model.json");
/// The person's own work comes first.
const THREADS: usize = 2;
/// The model leaves the memory after this time without a text. Reading it again takes less than half a second.
const REST: Duration = Duration::from_secs(5 * 60);

#[derive(Deserialize)]
struct Release {
    /// The commit of `model.onnx` on Hugging Face. It is the name of the folder too.
    commit: String,
    /// The model and its tokenizer.
    files: [Expected; 2],
}

#[derive(Deserialize)]
struct Expected {
    name: String,
    bytes: u64,
    sha256: String,
}

#[derive(Default)]
enum State {
    #[default]
    Resting,
    Awake(Box<Awake>),
    /// The files are not the ones that this code knows. They are not read again until `release` or the next start.
    Broken,
}

struct Awake {
    model: Model,
    tokenizer: Tokenizer,
    options: RunOptions,
    used: Instant,
}

pub struct LocalTextEmbedder {
    files: [Expected; 2],
    mark: String,
    folder: PathBuf,
    /// Desktop makes this file before it deletes the model.
    removing: PathBuf,
    state: Arc<Mutex<State>>,
}

impl LocalTextEmbedder {
    pub fn new(home: &Path) -> Self {
        let models = home.join("search-model");
        let Release { commit, files } =
            serde_json::from_str(RELEASE).expect("assets/search-model.json");
        // The same commit can hold more than one model, so the commit alone does not name it.
        let [model, tokenizer] = &files;
        Self {
            mark: format!("{} {} {}", model.sha256, tokenizer.sha256, kernels()),
            files,
            folder: models.join(commit),
            removing: models.join("removing"),
            state: Arc::default(),
        }
    }

    fn embed(&self, text: String) -> Result<Option<Vec<f32>>> {
        let mut state = lock(&self.state);
        if !self.has_model() {
            *state = State::Resting;
            return Ok(None);
        }
        if matches!(*state, State::Resting) {
            *state = State::Broken;
            let awake = Awake::read(&self.folder, &self.files).inspect_err(|error| {
                // A file that could not be opened now can be a good file at the next question.
                if error.is::<std::io::Error>() {
                    *state = State::Resting;
                }
            })?;
            *state = State::Awake(Box::new(awake));
            rest_later(Arc::downgrade(&self.state));
        }
        let State::Awake(awake) = &mut *state else {
            return Err(anyhow!("the search model cannot be used"));
        };
        awake.used = Instant::now();
        awake.embed(&text).map(Some)
    }
}

/// The instructions of the model: a question and a text to find start with different words.
impl TextEmbedderPort for LocalTextEmbedder {
    fn mark(&self) -> &str {
        &self.mark
    }

    fn has_model(&self) -> bool {
        self.folder.exists() && matches!(self.removing.try_exists(), Ok(false))
    }

    fn question(&self, text: &str) -> Result<Option<Vec<f32>>> {
        self.embed(format!("query: {text}"))
    }

    fn passage(&self, text: &str) -> Result<Option<Vec<f32>>> {
        self.embed(format!("passage: {text}"))
    }

    fn release(&self) {
        *lock(&self.state) = State::Resting;
    }
}

/// The int8 sums of these kernels differ a little. An index that moves to another PC does not mix the two.
fn kernels() -> &'static str {
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("avx512vnni") {
        return "x86_64-avx512vnni";
    }
    std::env::consts::ARCH
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

fn rest_later(state: Weak<Mutex<State>>) {
    std::thread::spawn(move || {
        let mut wait = REST;
        loop {
            std::thread::sleep(wait);
            let Some(state) = state.upgrade() else { return };
            let mut state = lock(&state);
            let State::Awake(awake) = &*state else { return };
            wait = REST.saturating_sub(awake.used.elapsed());
            if wait.is_zero() {
                *state = State::Resting;
                return;
            }
        }
    });
}

/// The bytes that were checked are the bytes that are used.
fn read(folder: &Path, expected: &Expected) -> Result<Vec<u8>> {
    let name = &expected.name;
    let file = folder.join(name);
    let bytes = std::fs::metadata(&file).context(name.clone())?.len();
    ensure!(bytes == expected.bytes, "{name} has a wrong size");
    let bytes = std::fs::read(&file).context(name.clone())?;
    let sum: String = (Sha256::digest(&bytes).iter())
        .map(|byte| format!("{byte:02x}"))
        .collect();
    ensure!(sum == expected.sha256, "{name} has wrong bytes");
    Ok(bytes)
}

impl Awake {
    fn read(folder: &Path, [model, tokenizer]: &[Expected; 2]) -> Result<Self> {
        let tokenizer = Tokenizer::read(&read(folder, tokenizer)?)?;
        Self::new(Model::load(read(folder, model)?)?, tokenizer)
    }

    fn new(model: Model, tokenizer: Tokenizer) -> Result<Self> {
        let mut options = RunOptions::default();
        options.thread_pool = Some(Arc::new(ThreadPool::with_num_threads(THREADS)));
        Ok(Self {
            model,
            tokenizer,
            options,
            used: Instant::now(),
        })
    }

    /// One text at a time. In a batch the padding changes the int8 scale, and then a text would change the vector of the
    /// text next to it.
    fn embed(&self, text: &str) -> Result<Vec<f32>> {
        let tokens = self.tokenizer.tokens(text);
        let count = tokens.len();
        let mut feed = Vec::new();
        for (name, numbers) in [
            ("input_ids", tokens),
            ("attention_mask", vec![1; count]),
            ("token_type_ids", vec![0; count]),
        ] {
            let numbers = NdTensor::from_data([1, count], numbers);
            feed.push((self.model.node_id(name)?, numbers.into()));
        }
        let output = self.model.node_id("last_hidden_state")?;
        let [output] = self
            .model
            .run_n(feed, [output], Some(self.options.clone()))?;
        let output: NdTensor<f32, 3> = output.try_into()?;
        let [_, _, size] = output.shape();
        // The meaning of the text is the mean of its tokens.
        let mut vector = vec![0.0_f32; size];
        for token in output.to_vec().chunks_exact(size) {
            std::iter::zip(&mut vector, token).for_each(|(sum, it)| *sum += it);
        }
        let length = vector.iter().map(|it| it * it).sum::<f32>().sqrt();
        ensure!(length.is_normal(), "the search model gave no direction");
        vector.iter_mut().for_each(|it| *it /= length);
        Ok(vector)
    }
}

#[cfg(test)]
mod tests;
