//! 봇에게 보내는 답의 schema 이다. OpenAI 의 strict 는 JSON Schema 의 일부만 받고, 벗어나면 턴이 답 없이 실패한다.
//! 가짜 봇은 이것을 알지 못하므로 만드는 곳에서 본다: 시험이 만든 schema 는 모두 여기를 지난다.
//! 규칙: <https://developers.openai.com/api/docs/guides/structured-outputs#supported-schemas>
use schemars::{JsonSchema, Schema, generate::SchemaSettings, transform::RecursiveTransform};
use serde_json::{Map, Value};

pub(super) fn output_schema<T: JsonSchema>() -> Value {
    let mut schema = SchemaSettings::draft2020_12()
        .with_transform(RecursiveTransform(|s: &mut Schema| {
            s.remove("format");
        }))
        .into_generator()
        .into_root_schema_for::<T>()
        .to_value();
    schema.as_object_mut().unwrap().remove("$schema");
    debug_assert_eq!(problem(&schema), None);
    schema
}

/// 문서가 받는다고 적은 낱말만 받는다. 문서에 없는 `oneOf` 와 `const` 는 거절한다: schemars 는 값에 `///` 주석이 있는
/// enum 을 이 둘로 만든다.
fn problem(root: &Value) -> Option<String> {
    if root["type"] != "object" {
        return Some("the root is not an object".into());
    }
    schema_problem(root, "#")
}

fn schema_problem(schema: &Value, at: &str) -> Option<String> {
    let Some(schema) = schema.as_object() else {
        return Some(format!("{at} is not a schema object"));
    };
    if schema.contains_key("$ref") && schema.len() > 1 {
        return Some(format!("{at} has words beside $ref"));
    }
    if schema.get("type").is_some_and(|kind| kind == "object")
        && let Some(problem) = object_problem(schema, at)
    {
        return Some(problem);
    }
    schema.iter().find_map(|(word, value)| {
        let at = format!("{at}/{word}");
        match word.as_str() {
            "type"
            | "title"
            | "description"
            | "required"
            | "additionalProperties"
            | "enum"
            | "$ref"
            | "minimum"
            | "maximum"
            | "minItems"
            | "maxItems"
            | "minLength"
            | "maxLength"
            | "pattern" => None,
            "items" => schema_problem(value, &at),
            "properties" | "$defs" => value
                .as_object()?
                .iter()
                .find_map(|(name, value)| schema_problem(value, &format!("{at}/{name}"))),
            "anyOf" => value
                .as_array()?
                .iter()
                .find_map(|value| schema_problem(value, &at)),
            _ => Some(format!("{at} is not supported")),
        }
    })
}

fn object_problem(schema: &Map<String, Value>, at: &str) -> Option<String> {
    if schema.get("additionalProperties") != Some(&Value::Bool(false)) {
        return Some(format!("{at} accepts other properties"));
    }
    let required = schema.get("required").and_then(Value::as_array);
    let mut names = schema.get("properties")?.as_object()?.keys();
    let optional = names.find(|name| {
        !required.is_some_and(|required| required.iter().any(|it| it == name.as_str()))
    })?;
    Some(format!("{at}/{optional} is not required"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[derive(JsonSchema)]
    #[serde(deny_unknown_fields)]
    #[allow(dead_code)]
    struct Told {
        kind: Kind,
    }

    #[derive(JsonSchema)]
    #[allow(dead_code)]
    enum Kind {
        Plain,
        /// 이 주석이 `oneOf` 를 만든다.
        Told,
    }

    #[test]
    #[should_panic(expected = "#/$defs/Kind/oneOf is not supported")]
    fn a_doc_comment_on_an_enum_value_is_found_before_it_is_sent() {
        output_schema::<Told>();
    }

    #[test]
    fn many_projects_copies_clauses_in_the_strict_schema() {
        let schema = super::super::listen::many::schema();
        assert_eq!(problem(&schema), None);
        let fields = schema["$defs"]["Turn"]["required"].as_array().unwrap();
        for field in [
            "number",
            "text",
            "occurrence",
            "project",
            "action",
            "appliesTo",
        ] {
            assert!(fields.contains(&json!(field)));
        }
    }

    #[test]
    fn strict_accepts_what_the_listener_asks_with_and_without_the_past_records() {
        let schema = super::super::listen::answer_schema;
        let schemas = [
            schema(false, false, false),
            schema(true, false, false),
            schema(true, true, false),
        ];
        for (schema, asked) in schemas
            .iter()
            .zip([(false, false), (true, false), (true, true)])
        {
            assert_eq!(problem(schema), None);
            // 앞의 말을 주면 거기에 이어지는지만 더 받는다.
            let mut with_before = super::super::listen::answer_schema(asked.0, asked.1, true);
            assert_eq!(problem(&with_before), None);
            let turn = &mut with_before["$defs"]["Turn"];
            let continues = turn["properties"]
                .as_object_mut()
                .unwrap()
                .remove("continues");
            assert_eq!(continues, Some(json!({"type": "boolean"})));
            let required = turn["required"].as_array_mut().unwrap().pop();
            assert_eq!(required, Some(json!("continues")));
            assert_eq!(with_before, *schema);
        }
        // 다시 찾을 수 있을 때만 검색어를 받고, 나머지 모양은 같다. 수와 길이에 상한이 있다.
        let [_, last, first] = &schemas;
        assert!(last["properties"].get("search").is_none());
        assert_eq!(first["required"], json!(["turns", "search"]));
        assert_eq!(first["$defs"]["Turn"], last["$defs"]["Turn"]);
        let terms = &first["$defs"]["Search"]["properties"]["terms"];
        assert_eq!(
            (&terms["minItems"], &terms["maxItems"]),
            (&json!(1), &json!(8))
        );
        assert_eq!(terms["items"]["maxLength"], 40);
        let [plain, wider, _] = schemas.map(|schema| schema["$defs"].clone());
        assert_eq!(
            wider["Action"]["enum"],
            json!([
                "reply", "partial", "unknown", "talk", "ask", "decide", "plan"
            ])
        );
        assert!(
            wider["Turn"]["required"]
                .as_array()
                .unwrap()
                .contains(&json!("subject"))
        );
        assert!(plain["Turn"]["properties"].get("subject").is_none());
        let keep = &wider["Keep"]["properties"];
        assert_eq!(
            (&keep["text"]["minLength"], &keep["text"]["maxLength"]),
            (&json!(1), &json!(200))
        );
        // 확인한 코드만 상태를 적는다.
        assert_eq!(wider["Kind"]["enum"], json!(["decision", "fact", "method"]));
        // 기록이 없을 때의 모양에 더하기만 한다.
        for (name, value) in plain["Turn"]["properties"].as_object().unwrap() {
            assert_eq!(&wider["Turn"]["properties"][name], value, "{name}");
        }
    }

    #[test]
    fn what_strict_refuses_is_found_at_any_depth() {
        let object = |properties: Value, required: Value| {
            json!({"type": "object", "additionalProperties": false,
                "properties": properties, "required": required})
        };
        let list = |items: Value| {
            object(
                json!({"list": {"type": "array", "items": items}}),
                json!(["list"]),
            )
        };
        let text = json!({"type": "string"});
        assert_eq!(problem(&list(text.clone())), None);
        for (refused, expected) in [
            (
                json!({"type": "array", "items": text}),
                "the root is not an object",
            ),
            (
                list(json!({"const": "a"})),
                "#/properties/list/items/const is not supported",
            ),
            (
                list(json!({"type": "string", "format": "uint64"})),
                "#/properties/list/items/format is not supported",
            ),
            (
                list(json!(true)),
                "#/properties/list/items is not a schema object",
            ),
            (
                list(json!({"$ref": "#/$defs/A", "description": "a"})),
                "#/properties/list/items has words beside $ref",
            ),
            (
                list(json!({"type": "object", "properties": {}})),
                "#/properties/list/items accepts other properties",
            ),
            (
                list(object(json!({"a": text}), json!([]))),
                "#/properties/list/items/a is not required",
            ),
            (
                list(json!({"anyOf": [text, {"allOf": []}]})),
                "#/properties/list/items/anyOf/allOf is not supported",
            ),
        ] {
            assert_eq!(problem(&refused).as_deref(), Some(expected));
        }
    }
}
