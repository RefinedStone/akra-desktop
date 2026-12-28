//! 커널이 화면에 보내는 글의 code 와 영어이다 (plan 60 §4.3). 화면은 code 로 자기 말의 글을 고르고, 모르는 code 이면
//! 함께 온 영어를 보인다.

/// 전송 글자는 이름의 snake_case 이다. 이름과 영어 글을 한 번에 적는다.
macro_rules! kernel_texts {
    ($(#[$meta:meta])* pub enum $name:ident { $($variant:ident => $english:literal,)+ }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
        #[serde(rename_all = "snake_case")]
        pub enum $name { $($variant,)+ }

        impl $name {
            pub const ALL: &'static [Self] = &[$(Self::$variant,)+];

            pub fn english(self) -> &'static str {
                match self { $(Self::$variant => $english,)+ }
            }
        }
    };
}
pub(crate) use kernel_texts;
