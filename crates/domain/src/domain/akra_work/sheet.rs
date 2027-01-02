//! 일마다 다르게 그리는 한 장의 부품 네 가지이다 (plan 65 "한 장의 구성"). 이름, 순서, 표의 칸은 기획 봇이 정한다.
//! 진행 상태를 적을 칸은 없다. 상태가 있는 줄은 일 조각이나 결정의 id 를 가리키고, 화면이 그 값을 장부에서 읽는다.
use serde::{Deserialize, Serialize};

pub const MAX_SHEET_PARTS: usize = 6;
pub const MAX_OPEN_SHEET_PARTS: usize = 3;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SheetPart {
    pub id: String,
    pub title: Option<String>,
    /// 지금 중요하지 않아 접어 둔다. 사람이 펴거나 접은 것은 화면이 기억한다.
    pub folded: bool,
    pub body: SheetBody,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum SheetBody {
    Text {
        text: String,
    },
    List {
        rows: Vec<ListRow>,
    },
    Facts {
        rows: Vec<FactRow>,
    },
    /// 줄마다 칸의 수가 `columns` 와 같다.
    Table {
        columns: Vec<String>,
        rows: Vec<Vec<String>>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum ListRow {
    /// 제목, 상태, 까닭, PR 은 그 일 조각에서 온다.
    Chunk { chunk_id: String },
    Text {
        text: String,
        mark: Option<RowMark>,
        note: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum FactRow {
    /// 이름, 값, 출처, 조사 중인지는 그 결정에서 온다.
    Decision { decision_id: String },
    Value {
        name: String,
        value: String,
        source: String,
        mark: Option<RowMark>,
    },
}

/// 알아낸 것의 표시이다. 일이 끝났다는 뜻으로 쓰지 않는다.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RowMark {
    /// 아직 모른다.
    Open,
    /// 맞다.
    Yes,
    /// 아니다.
    No,
    /// 사람이 볼 것이다.
    Attention,
}
