//! The small tokenizer has the pieces and the spelling rules of the real one that these invented texts need. The small
//! model uses the int8 operations of the real one. The expected numbers are from the reference programs: `tokenizers`
//! 0.23.3 and `onnxruntime` 1.32.0.
use super::*;

const SMALL: &str = include_str!("tests/small_tokenizer.json");

fn small() -> (Tokenizer, serde_json::Value) {
    let file: serde_json::Value = serde_json::from_str(SMALL).unwrap();
    let tokenizer = Tokenizer::read(file["tokenizer"].to_string().as_bytes()).unwrap();
    (tokenizer, file)
}

struct Home(PathBuf);

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn home() -> Home {
    let name = format!("text-embedder-{:032x}", rand::random::<u128>());
    Home(crate::test_utils::platform_safe_temp_dir().join(name))
}

/// Korean, English, emoji, wide letters, separate Korean letters, code, a text that is too long, and unknown letters.
#[test]
fn the_tokens_are_the_tokens_of_the_reference_program() {
    let (tokenizer, file) = small();
    let cases = file["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 15);
    for case in cases {
        let text = case["text"].as_str().unwrap();
        let times = case["times"].as_u64().unwrap() as usize;
        let expected: Vec<i32> = serde_json::from_value(case["tokens"].clone()).unwrap();
        assert_eq!(tokenizer.tokens(&text.repeat(times)), expected, "{text:?}");
    }
}

#[test]
fn a_tokenizer_of_another_shape_is_an_error() {
    for wrong in [
        "",
        "{}",
        r#"{"normalizer":{"normalizers":[]},"model":{"vocab":[]}}"#,
    ] {
        assert!(Tokenizer::read(wrong.as_bytes()).is_err(), "{wrong}");
    }
}

/// The int8 code is different on each processor, so every CI system runs it.
#[test]
fn the_vector_is_the_vector_of_the_reference_program() {
    let model = Model::load(include_bytes!("tests/small_model.onnx").to_vec()).unwrap();
    let awake = Awake::new(model, small().0).unwrap();
    let cases: [(String, [f32; 16]); 3] = [
        (
            "passage: How do we pay for the refund?".into(),
            [
                0.13551, 0.07299, 0.3175, 0.04549, 0.28244, -0.17639, 0.18642, -0.05366, 0.2983,
                -0.09273, -0.00215, -0.03437, 0.21506, 0.07419, -0.25347, 0.71424,
            ],
        ),
        (
            "query: 환불은 며칠 전까지 받기로 했지?".into(),
            [
                0.2206, 0.02025, -0.27268, 0.36953, -0.0675, 0.12535, -0.36883, -0.38693, 0.04256,
                -0.11343, 0.21864, 0.42753, 0.02319, -0.35475, 0.13303, 0.21132,
            ],
        ),
        (
            format!("passage: {}", "오래된 결정은 index 에 남는다. ".repeat(100)),
            [
                0.38928, -0.06723, 0.34741, 0.03893, 0.01913, -0.28403, 0.45338, -0.08743, 0.0154,
                -0.53445, 0.12357, -0.22795, 0.0059, 0.22022, 0.04602, 0.15409,
            ],
        ),
    ];
    for (text, expected) in cases {
        let vector = awake.embed(&text).unwrap();
        assert_eq!(vector.len(), 16);
        let far = std::iter::zip(&vector, expected).map(|(a, b)| (a - b).abs());
        assert!(far.fold(0.0, f32::max) < 0.002, "{vector:?}");
    }
}

#[test]
fn without_the_folder_there_is_no_vector_and_no_error() {
    let home = home();
    let embedder = LocalTextEmbedder::new(&home.0);
    assert_eq!(embedder.question("환불").unwrap(), None);
    assert_eq!(embedder.passage("환불").unwrap(), None);
    // A download that did not finish has another name.
    std::fs::create_dir_all(home.0.join("search-model/.stage-1")).unwrap();
    assert_eq!(embedder.question("환불").unwrap(), None);
}

#[test]
fn wrong_files_are_refused_and_looked_at_again_only_after_a_release() {
    let home = home();
    let embedder = LocalTextEmbedder::new(&home.0);
    let folder = home.0.join("search-model").join(COMMIT);
    std::fs::create_dir_all(&folder).unwrap();
    let error = |text: &str| format!("{:#}", embedder.question(text).unwrap_err());
    assert!(error("환불").contains(TOKENIZER.name));
    // The next question does not read the files.
    assert_eq!(error("환불"), "the search model cannot be used");
    embedder.release();
    // The right size, and not the right bytes.
    let file = std::fs::File::create(folder.join(TOKENIZER.name)).unwrap();
    file.set_len(TOKENIZER.bytes).unwrap();
    drop(file);
    assert_eq!(error("환불"), "tokenizer.json has wrong bytes");
    // Desktop begins to delete the model.
    std::fs::write(home.0.join("search-model/removing"), "").unwrap();
    assert_eq!(embedder.question("환불").unwrap(), None);
    std::fs::remove_dir_all(&folder).unwrap();
}

/// Set `AKRA_TEST_MODEL_HOME` to a folder that has `search-model/<commit>/` with the real files.
#[test]
#[ignore = "needs the model of 118 MB"]
fn the_real_model_puts_the_same_meaning_together() {
    let home = PathBuf::from(std::env::var("AKRA_TEST_MODEL_HOME").unwrap());
    let embedder = LocalTextEmbedder::new(&home);
    let start = Instant::now();
    let question = embedder
        .question("환불은 며칠 전까지 받기로 했지?")
        .unwrap()
        .unwrap();
    println!("the first question: {:?}", start.elapsed());
    let start = Instant::now();
    for _ in 0..20 {
        embedder
            .question("환불은 며칠 전까지 받기로 했지?")
            .unwrap();
    }
    println!("a question: {:?}", start.elapsed() / 20);
    let long = "정한 것은 표에 먼저 적고 나서 바꿉니다. ".repeat(20);
    let start = Instant::now();
    for _ in 0..20 {
        embedder
            .passage(&long[..long.char_indices().nth(400).unwrap().0])
            .unwrap();
    }
    println!("a window of 400 letters: {:?}", start.elapsed() / 20);
    let near = |text: &str| -> f32 {
        let passage = embedder.passage(text).unwrap().unwrap();
        std::iter::zip(&question, passage).map(|(a, b)| a * b).sum()
    };
    let right = near("취소하면 돈은 사흘 전까지 전액 돌려줍니다");
    let wrong = near("서버의 로그는 매일 자정에 새 파일로 나눈다");
    println!("near {right}, far {wrong}");
    assert!(question.len() == 384 && right > wrong + 0.02);
    embedder.release();
    let start = Instant::now();
    embedder.question("다시").unwrap().unwrap();
    println!("the first question after a rest: {:?}", start.elapsed());
}
