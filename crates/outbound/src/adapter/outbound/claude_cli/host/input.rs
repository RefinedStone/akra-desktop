//! 사람이 보낸 글과 그림이다. v2 `UserInput`, Claude 의 기록, `claude` 의 stdin 사이를 옮긴다.
use serde_json::{Value, json};

const MAX_PREVIEW_CHARS: usize = 512;
/// API 가 받는 그림이다. Desktop 이 붙이는 종류와 같다.
const IMAGE_TYPES: [&str; 4] = ["image/png", "image/jpeg", "image/webp", "image/gif"];
/// 그림만 보냈거나, 기록에 그림의 값이 없다.
pub(super) const UNREAD_IMAGE: &str = "[이미지]";

pub(super) struct UserInput {
    pub text: String,
    /// shortcut: 저장소의 줄에 그대로 둔다. 저장소가 커져 Gateway 의 시작이 느려지면 파일로 뺀다.
    pub images: Vec<Image>,
}

impl UserInput {
    /// 제목이 없는 대화의 이름이다.
    pub(super) fn preview(&self) -> String {
        if self.text.is_empty() {
            return UNREAD_IMAGE.to_string();
        }
        self.text.chars().take(MAX_PREVIEW_CHARS).collect()
    }

    /// `claude --input-format stream-json` 의 한 줄이다. API 는 빈 글을 받지 않는다.
    pub(super) fn stream_json(&self) -> String {
        let text = (!self.text.is_empty()).then(|| json!({ "type": "text", "text": self.text }));
        let images = self.images.iter().map(|image| {
            json!({ "type": "image", "source": {
                "type": "base64", "media_type": image.media_type, "data": image.data,
            }})
        });
        let content: Vec<Value> = text.into_iter().chain(images).collect();
        let message = json!({ "type": "user", "message": { "role": "user", "content": content } });
        format!("{message}\n")
    }
}

pub(super) struct Image {
    media_type: String,
    data: String,
}

impl Image {
    fn new(media_type: &str, data: &str) -> Option<Self> {
        (IMAGE_TYPES.contains(&media_type) && !data.is_empty()).then(|| Self {
            media_type: media_type.to_string(),
            data: data.to_string(),
        })
    }

    pub(super) fn from_data_url(url: &str) -> Option<Self> {
        let (media_type, data) = url.strip_prefix("data:")?.split_once(";base64,")?;
        Self::new(media_type, data)
    }

    /// Claude 의 기록에 있는 그림 덩어리이다.
    pub(super) fn from_block(block: &Value) -> Option<Self> {
        let source = &block["source"];
        Self::new(source["media_type"].as_str()?, source["data"].as_str()?)
    }

    pub(super) fn url(&self) -> String {
        format!("data:{};base64,{}", self.media_type, self.data)
    }
}
