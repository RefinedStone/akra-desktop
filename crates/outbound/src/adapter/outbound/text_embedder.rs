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
use sha2::{Digest, Sha256};

use crate::application::port::outbound::text_embedder_port::TextEmbedderPort;

mod tokens;
use tokens::Tokenizer;

/// The commit of `model.onnx` on Hugging Face. It is the name of the folder too.
pub const COMMIT: &str = "761b726dd34fb83930e26aab4e9ac3899aa1fa78";
const MODEL: Expected = Expected {
    name: "model.onnx",
    bytes: 118_308_185,
    sha256: "f80102d3f2a1229f387d3c81909990d8945513e347b0eab049f7de3c6f98c193",
};
const TOKENIZER: Expected = Expected {
    name: "tokenizer.json",
    bytes: 17_082_730,
    sha256: "0b44a9d7b51c3c62626640cda0e2c2f70fdacdc25bbbd68038369d14ebdf4c39",
};
/// The person's own work comes first.
const THREADS: usize = 2;
/// The model leaves the memory after this time without a text. Reading it again takes less than half a second.
const REST: Duration = Duration::from_secs(5 * 60);

struct Expected {
    name: &'static str,
    bytes: u64,
    sha256: &'static str,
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
    folder: PathBuf,
    /// Desktop makes this file before it deletes the model.
    removing: PathBuf,
    state: Arc<Mutex<State>>,
}

impl LocalTextEmbedder {
    pub fn new(home: &Path) -> Self {
        let models = home.join("search-model");
        Self {
            folder: models.join(COMMIT),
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
            let awake = Awake::read(&self.folder).inspect_err(|error| {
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
    let file = folder.join(expected.name);
    let bytes = std::fs::metadata(&file).context(expected.name)?.len();
    ensure!(
        bytes == expected.bytes,
        "{} has a wrong size",
        expected.name
    );
    let bytes = std::fs::read(&file).context(expected.name)?;
    let sum: String = (Sha256::digest(&bytes).iter())
        .map(|byte| format!("{byte:02x}"))
        .collect();
    ensure!(sum == expected.sha256, "{} has wrong bytes", expected.name);
    Ok(bytes)
}

impl Awake {
    fn read(folder: &Path) -> Result<Self> {
        let tokenizer = Tokenizer::read(&read(folder, &TOKENIZER)?)?;
        Self::new(Model::load(read(folder, &MODEL)?)?, tokenizer)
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
