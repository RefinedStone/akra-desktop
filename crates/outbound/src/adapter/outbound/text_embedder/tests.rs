//! The small tokenizer has the pieces and the spelling rules of the real one that these invented texts need. The small
//! model uses the int8 operations of the real one. The expected numbers are from the reference programs: `tokenizers`
//! 0.23.3 and `onnxruntime` 1.32.0.
use super::tokens::MOST;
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

/// The reference program reads the names of its special tokens, such as `<mask>`, as one token. This one reads letters.
#[test]
fn strange_texts_give_tokens_too() {
    let (tokenizer, _) = small();
    let long = "가".repeat(6_000);
    for text in [
        "<s>",
        "a<mask>b</s><pad><unk>",
        "\0",
        "\u{301}",
        "\u{200d}\u{fe0f}",
        "\u{202e}\r\n\t",
        " ",
        &long,
    ] {
        let tokens = tokenizer.tokens(text);
        assert!((2..=MOST).contains(&tokens.len()), "{text:?}");
        assert_eq!((tokens[0], tokens[tokens.len() - 1]), (0, 2), "{text:?}");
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

/// The int8 code is different on each processor, so the native checks run this on Windows and macOS too. The weights have
/// 7 bits: with 8 bits the sums of a processor without VNNI overflow, and its numbers are a little different.
#[test]
fn the_vector_is_the_vector_of_the_reference_program() {
    let model = Model::load(include_bytes!("tests/small_model.onnx").to_vec()).unwrap();
    let awake = Awake::new(model, small().0).unwrap();
    let cases: [(String, [f32; 16]); 3] = [
        (
            "passage: How do we pay for the refund?".into(),
            [
                0.13412, 0.07254, 0.31812, 0.0458, 0.28269, -0.17648, 0.18563, -0.05407, 0.29774,
                -0.09269, -0.00382, -0.03494, 0.21345, 0.07372, -0.25387, 0.71491,
            ],
        ),
        (
            "query: 환불은 며칠 전까지 받기로 했지?".into(),
            [
                0.21958, 0.02008, -0.27353, 0.36778, -0.06717, 0.12602, -0.37024, -0.38721,
                0.04243, -0.11255, 0.21907, 0.42757, 0.02121, -0.35468, 0.13245, 0.21172,
            ],
        ),
        (
            format!("passage: {}", "오래된 결정은 index 에 남는다. ".repeat(100)),
            [
                0.38771, -0.06773, 0.3467, 0.03869, 0.02011, -0.28509, 0.45306, -0.08803, 0.0152,
                -0.53561, 0.12282, -0.2291, 0.00463, 0.21927, 0.04628, 0.15418,
            ],
        ),
    ];
    for (text, expected) in cases {
        let vector = awake.embed(&text).unwrap();
        assert_eq!(vector.len(), 16);
        let cosine: f32 = std::iter::zip(&vector, expected).map(|(a, b)| a * b).sum();
        assert!(cosine > 0.9999, "{cosine} {vector:?}");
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
fn a_file_that_is_missing_is_looked_at_again_and_a_wrong_file_only_after_a_release() {
    let home = home();
    let embedder = LocalTextEmbedder::new(&home.0);
    let folder = embedder.folder.clone();
    let [_, tokenizer] = &embedder.files;
    std::fs::create_dir_all(&folder).unwrap();
    let error = |text: &str| format!("{:#}", embedder.question(text).unwrap_err());
    assert!(error("환불").contains(&tokenizer.name));
    assert!(error("환불").contains(&tokenizer.name));
    // The right size, and not the right bytes.
    let file = std::fs::File::create(folder.join(&tokenizer.name)).unwrap();
    file.set_len(tokenizer.bytes).unwrap();
    drop(file);
    assert_eq!(error("환불"), "tokenizer.json has wrong bytes");
    // The next question does not read the files.
    assert_eq!(error("환불"), "the search model cannot be used");
    embedder.release();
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
    assert_eq!(question.len(), 384);
    // The numbers of an x86 processor with VNNI. Every processor has to give them.
    assert!((right - 0.860954).abs() < 0.0005 && (wrong - 0.774512).abs() < 0.0005);
    embedder.release();
    let start = Instant::now();
    embedder.question("다시").unwrap().unwrap();
    println!("the first question after a rest: {:?}", start.elapsed());
}
