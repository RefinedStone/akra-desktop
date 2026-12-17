//! plan 43 §5.5 계량 가드이다. dot 시도의 앞뒤로 읽은 계정 사용량의 차이를 "계정 사용량 변화 신호"로 적는다.
//! dot 의 사용량 자체가 아니다: 같은 버킷에 보이는 변화만 잡고, 같은 시간의 다른 사용도 차이에 들어간다.

/// 숫자로 적은 마지막 두 시도가 모두 이 값(퍼센트 포인트)을 넘으면 `dot_room` 회로를 연다.
// shortcut: 고정값이다 (Q-43-5 의 권장값). 정책 값 `usage_ceiling_percent` 로 옮기는 것은 쓰임을 본 뒤에 한다.
pub(crate) const DOT_USAGE_CEILING_PERCENT: i32 = 2;
/// 상한을 넘었을 때 `dot_room` 회로를 여는 시간이다.
pub(crate) const DOT_USAGE_HOLD_MS: i64 = 24 * 60 * 60 * 1000;

/// 한 번 읽은 계정 사용량이다 (로컬 app-server `account/rateLimits/read` 의 `codex` 버킷).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UsageReading {
    /// 계정 지문이다. 같은 계정인지 견주는 데만 쓴다. 기록하지 않는다.
    pub account: String,
    pub limit_id: String,
    /// primary, secondary 의 차례이다.
    pub windows: Vec<UsageWindow>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UsageWindow {
    /// `primary` 나 `secondary` 이다.
    pub slot: &'static str,
    pub minutes: Option<i64>,
    pub resets_at: Option<i64>,
    pub used_percent: i32,
}

/// dot 시도 하나의 계정 사용량 변화이다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UsageChange {
    /// 퍼센트 포인트이다. 창 여럿이면 가장 큰 차이이다.
    Points(i32),
    /// 읽지 못했거나, 계정, 버킷, 창이 다르다. 넘음으로도, 넘지 않음으로도 세지 않는다.
    Unknown,
}

/// 앞뒤 읽기의 차이이다. 계정, 버킷, 창(자리, 길이, 초기화 시각)이 모두 같을 때만 숫자이다. 창이 그 사이에 초기화되면
/// 차이가 실제보다 작거나 음수이므로 모른다.
pub(crate) fn usage_change(
    before: Option<&UsageReading>,
    after: Option<&UsageReading>,
) -> UsageChange {
    let (Some(before), Some(after)) = (before, after) else {
        return UsageChange::Unknown;
    };
    let same_window = |a: &UsageWindow, b: &UsageWindow| {
        a.slot == b.slot
            && a.minutes == b.minutes
            && a.resets_at.is_some()
            && a.resets_at == b.resets_at
    };
    if before.account != after.account
        || before.limit_id != after.limit_id
        || before.windows.is_empty()
        || before.windows.len() != after.windows.len()
        || !before
            .windows
            .iter()
            .zip(&after.windows)
            .all(|(a, b)| same_window(a, b))
    {
        return UsageChange::Unknown;
    }
    before
        .windows
        .iter()
        .zip(&after.windows)
        .map(|(a, b)| b.used_percent - a.used_percent)
        .try_fold(0, |max, points| (points >= 0).then_some(max.max(points)))
        .map_or(UsageChange::Unknown, UsageChange::Points)
}

/// 숫자로 적은 마지막 두 시도(새것부터)가 모두 상한을 넘었다.
pub(crate) fn over_usage_ceiling(last_two: &[i32]) -> bool {
    last_two.len() == 2
        && last_two
            .iter()
            .all(|points| *points > DOT_USAGE_CEILING_PERCENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reading(account: &str, used: [i32; 2], resets: [i64; 2]) -> UsageReading {
        UsageReading {
            account: account.into(),
            limit_id: "codex".into(),
            windows: vec![
                UsageWindow {
                    slot: "primary",
                    minutes: Some(300),
                    resets_at: Some(resets[0]),
                    used_percent: used[0],
                },
                UsageWindow {
                    slot: "secondary",
                    minutes: Some(10_080),
                    resets_at: Some(resets[1]),
                    used_percent: used[1],
                },
            ],
        }
    }

    #[test]
    fn only_the_same_account_bucket_and_windows_give_a_number() {
        let before = reading("a", [10, 40], [100, 900]);
        let after = reading("a", [13, 41], [100, 900]);
        assert_eq!(
            usage_change(Some(&before), Some(&after)),
            UsageChange::Points(3)
        );
        assert_eq!(
            usage_change(Some(&before), Some(&before)),
            UsageChange::Points(0)
        );
        let unknown = [
            reading("b", [13, 41], [100, 900]),
            // 창이 초기화되었다: 단순 차이는 음수이다.
            reading("a", [1, 41], [400, 900]),
            reading("a", [13, 41], [100, 1_500]),
            UsageReading {
                limit_id: "other".into(),
                ..after.clone()
            },
            UsageReading {
                windows: after.windows[..1].to_vec(),
                ..after.clone()
            },
            // 같은 창인데 줄었다: 믿지 않는다.
            reading("a", [9, 41], [100, 900]),
        ];
        for after in &unknown {
            assert_eq!(
                usage_change(Some(&before), Some(after)),
                UsageChange::Unknown,
                "{after:?}"
            );
        }
        assert_eq!(usage_change(None, Some(&before)), UsageChange::Unknown);
        assert_eq!(usage_change(Some(&before), None), UsageChange::Unknown);
        let mut no_reset = before.clone();
        no_reset.windows.iter_mut().for_each(|w| w.resets_at = None);
        assert_eq!(
            usage_change(Some(&no_reset), Some(&no_reset)),
            UsageChange::Unknown
        );
    }

    #[test]
    fn the_ceiling_needs_two_numbers_both_over() {
        assert!(over_usage_ceiling(&[3, 5]));
        assert!(!over_usage_ceiling(&[3, 2]));
        assert!(!over_usage_ceiling(&[3]));
        assert!(!over_usage_ceiling(&[]));
    }
}
