//! app-server 의 `commandExecution` 항목 하나를 `gh pr create` 관찰로 정규화한다 (#2819).
//! 모르는 모양은 버린다: 복합 명령, 셸 메타 문자, 여러 동작, 실패, 여러 URL 출력. 모델의 답 글(agentMessage)은
//! 여기에 오지 않는다.
use serde_json::Value;

use crate::domain::pr_creation_offer::ObservedCommand;

/// 셸이 해석하는 문자이다. 하나라도 있으면 argv 를 확신할 수 없다.
const SHELL_META: &[char] = &[
    ';', '&', '|', '`', '$', '(', ')', '<', '>', '\\', '\n', '\r', '*', '?', '~', '#', '!', '{',
    '}',
];

pub(super) fn observed_pr_command(thread_id: &str, item: &Value) -> Option<ObservedCommand> {
    if item["type"].as_str() != Some("commandExecution")
        || item["status"].as_str() != Some("completed")
    {
        return None;
    }
    let exit_code = i32::try_from(item["exitCode"].as_i64()?).ok()?;
    let argv = single_action_argv(&item["commandActions"])?;
    if exit_code != 0 || !argv.starts_with(&["gh".into(), "pr".into(), "create".into()]) {
        return None;
    }
    Some(ObservedCommand {
        argv,
        exit_code: Some(exit_code),
        pr_url: single_pr_url(item["aggregatedOutput"].as_str()?)?.to_owned(),
        thread_id: thread_id.to_owned(),
        item_id: non_empty(&item["id"])?.to_owned(),
        cwd: non_empty(&item["cwd"])?.to_owned(),
        started_at: item["startedAtMs"].as_u64()? / 1000,
        completed_at: item["completedAtMs"].as_u64()?.div_ceil(1000),
    })
}

fn non_empty(value: &Value) -> Option<&str> {
    value.as_str().filter(|value| !value.is_empty())
}

/// `item.command` 은 `/bin/zsh -lc "..."` 로 감싸여 있다. 감싸지 않은 글은 동작이 하나일 때만 쓴다.
fn single_action_argv(actions: &Value) -> Option<Vec<String>> {
    let [action] = actions.as_array()?.as_slice() else {
        return None;
    };
    split_words(action["command"].as_str()?)
}

/// 작은따옴표와 큰따옴표만 아는 단어 나누기이다. 메타 문자가 있으면 따옴표 안이라도 버린다.
fn split_words(command: &str) -> Option<Vec<String>> {
    if command.contains(SHELL_META) {
        return None;
    }
    let mut words = Vec::new();
    let mut word = String::new();
    let mut in_word = false;
    let mut quote: Option<char> = None;
    for character in command.chars() {
        match (quote, character) {
            (Some(open), close) if open == close => quote = None,
            (Some(_), inner) => word.push(inner),
            (None, '\'' | '"') => {
                quote = Some(character);
                in_word = true;
            }
            (None, space) if space.is_whitespace() => {
                if in_word {
                    words.push(std::mem::take(&mut word));
                    in_word = false;
                }
            }
            (None, plain) => {
                word.push(plain);
                in_word = true;
            }
        }
    }
    if quote.is_some() {
        return None;
    }
    if in_word {
        words.push(word);
    }
    Some(words)
}

/// 마지막 비지 않은 줄이 URL 하나이고 다른 줄에 GitHub 주소가 없어야 한다. URL 의 모양은 domain 이 검사한다.
fn single_pr_url(output: &str) -> Option<&str> {
    let mut lines = output
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty());
    let last = lines.next_back()?;
    if lines.any(|line| line.contains("github.com/")) {
        return None;
    }
    Some(last)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /*
     * codex-cli 0.172.0 의 실제 `item/completed` 항목(2026-12-08)을 줄인 것이다. echo 대신 `gh pr create` 를, 출력은
     * GitHub URL 로 바꾸었다. `command` 는 셸로 감싸여 있고 `commandActions` 가 감싸지 않은 글을 가진다.
     */
    fn fixture() -> Value {
        json!({
            "type": "commandExecution",
            "id": "exec-d7a666b9-b78f-439e-b2d2-f93852ba7e95",
            "pluginId": null,
            "scriptPath": null,
            "command": "/bin/zsh -lc 'gh pr create --title \"a b\" --body x'",
            "cwd": "/private/tmp/akfx",
            "processId": "83189",
            "source": "unifiedExecStartup",
            "status": "completed",
            "commandActions": [
                {"type": "unknown", "command": "gh pr create --title \"a b\" --body x"}
            ],
            "aggregatedOutput": "\nCreating pull request for feature into dev in example/repo\n\nhttps://github.com/example/repo/pull/1\n",
            "exitCode": 0,
            "durationMs": 1250,
            "startedAtMs": 1_796_710_804_459_u64,
            "completedAtMs": 1_796_710_805_709_u64
        })
    }

    fn with(change: impl FnOnce(&mut Value)) -> Value {
        let mut item = fixture();
        change(&mut item);
        item
    }

    #[test]
    fn the_real_command_shape_becomes_one_observation() {
        let observed = observed_pr_command("thread", &fixture()).unwrap();
        assert_eq!(
            observed.argv,
            ["gh", "pr", "create", "--title", "a b", "--body", "x"]
        );
        assert_eq!(observed.pr_url, "https://github.com/example/repo/pull/1");
        assert_eq!(observed.cwd, "/private/tmp/akfx");
        assert_eq!(
            observed.item_id,
            "exec-d7a666b9-b78f-439e-b2d2-f93852ba7e95"
        );
        assert_eq!(
            (observed.started_at, observed.completed_at),
            (1_796_710_804, 1_796_710_806)
        );
        assert_eq!(observed.pr().unwrap().number(), 1);
    }

    #[test]
    fn uncertain_commands_and_outputs_are_not_observations() {
        let rejected = [
            // 실제 앞 줄의 복합 명령이다.
            with(|item| {
                item["commandActions"][0]["command"] = json!(
                    "echo 'Creating pull request' && echo https://github.com/example/repo/pull/1"
                );
            }),
            with(|item| {
                item["commandActions"][0]["command"] = json!("gh pr create --title \"$(cat t)\"");
            }),
            with(|item| {
                item["commandActions"][0]["command"] = json!("gh pr create --fill\ngh pr merge")
            }),
            with(|item| item["commandActions"][0]["command"] = json!("echo gh pr create")),
            with(|item| item["commandActions"][0]["command"] = json!("gh pr create --title 'open")),
            with(|item| {
                item["commandActions"] = json!([
                    {"type": "unknown", "command": "gh pr create --fill"},
                    {"type": "unknown", "command": "gh pr create --fill"}
                ]);
            }),
            with(|item| item["exitCode"] = json!(1)),
            with(|item| item["exitCode"] = Value::Null),
            with(|item| item["status"] = json!("failed")),
            with(|item| {
                item["aggregatedOutput"] = json!(
                    "https://github.com/example/repo/pull/1\nhttps://github.com/example/repo/pull/2\n"
                );
            }),
            with(|item| {
                item["aggregatedOutput"] = json!(
                    "warning: see https://github.com/x/y\nhttps://github.com/example/repo/pull/1"
                )
            }),
            with(|item| item["startedAtMs"] = Value::Null),
            with(|item| item["cwd"] = json!("")),
            with(|item| item["type"] = json!("agentMessage")),
        ];
        for item in rejected {
            assert!(observed_pr_command("thread", &item).is_none(), "{item}");
        }
    }

    #[test]
    fn a_prose_url_in_the_last_line_is_left_for_the_domain_to_reject() {
        let item = with(|item| {
            item["aggregatedOutput"] = json!("Created https://github.com/example/repo/pull/1");
        });
        let observed = observed_pr_command("thread", &item).unwrap();
        assert!(observed.pr().is_none());
    }
}
