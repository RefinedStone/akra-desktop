//! 한 시도는 열린 동안 한 종류의 자리만 쓴다. 자리의 주인은 장부의 시도 id 이다.
use std::collections::{BTreeMap, BTreeSet};

use super::Work;
use super::attempt::{Attempt, AttemptState, Role};
use super::engine::Engine;
use super::speech::ProjectKey;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Place {
    Codex,
    Kernel,
    Dot,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub codex: usize,
    pub kernel: usize,
    pub dot: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            codex: 3,
            kernel: 2,
            dot: 3,
        }
    }
}

impl Limits {
    pub fn for_place(self, place: Place) -> usize {
        match place {
            Place::Codex => self.codex,
            Place::Kernel => self.kernel,
            Place::Dot => self.dot,
        }
    }
}

/// dot 의 결과를 다시 보는 시각이다. 마지막 시각을 지나는 것만으로 자리를 놓지 않는다.
/// 관찰한 횟수가 이 표의 끝에 이르러야 한다.
pub const DOT_DEADLINES: [i64; 3] = [5 * 60_000, 15 * 60_000, 45 * 60_000];

impl Place {
    /// Gateway 가 장부에 남긴 시도만 센다. 듣기는 이 시도를 만들지 않는다.
    /// 보내는 중과 수신 여부를 모를 때도 자리 하나를 쓴다. kernel 이 PR 을 내고
    /// Akra 가 검사를 지켜보는 동안에는 kernel 자리를 쓰지 않는다.
    pub fn held_by(attempt: &Attempt) -> Option<Self> {
        match attempt.engine {
            Engine::Codex
                if matches!(attempt.state, AttemptState::Sending | AttemptState::Thrown) =>
            {
                Some(if attempt.role == Role::Build {
                    Self::Kernel
                } else {
                    Self::Codex
                })
            }
            Engine::Dot
                if attempt.throw.is_none()
                    && attempt.role != Role::Build
                    && matches!(attempt.state, AttemptState::Sending | AttemptState::Thrown) =>
            {
                Some(Self::Dot)
            }
            Engine::Dot if waits_for_dot(attempt) => Some(Self::Dot),
            _ => None,
        }
    }
}

fn waits_for_dot(attempt: &Attempt) -> bool {
    let seen = attempt.observation.as_ref().map_or(0, |o| o.deadlines_seen);
    attempt.throw.is_some()
        && !attempt.state.is_closed()
        && attempt.state != AttemptState::Passed
        && (attempt.linked.is_some()
            || attempt.state == AttemptState::Again
            || usize::from(seen) < DOT_DEADLINES.len())
}

/// 사람의 중단 요청과 별개로, 이 시도가 실제로 끝났는지에 대한 증거이다.
/// kernel 에 시도 id 가 보이지 않는 것만으로는 미전송을 확정할 수 없다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Execution {
    NotSent,
    Unknown,
    Running,
    Finished,
}

/// 일은 즉시 Stopped 가 된다. 이와 함께 써도 되는 시도의 변경만 돌려준다.
/// 아직 끝나지 않았으면 기존 시도 id 와 상태를 그대로 장부에 남긴다. 다시 켜도
/// held_by 가 같은 자리를 센다. 끝을 확인한 바로 그 id 에만 Finished 를 적용한다.
pub fn stop_change(attempt: &Attempt, execution: Execution) -> Option<Attempt> {
    if attempt.state.is_closed() {
        return None;
    }
    if matches!(Place::held_by(attempt), Some(Place::Codex | Place::Kernel))
        && matches!(execution, Execution::Running | Execution::Unknown)
    {
        return None;
    }
    let mut closed = attempt.clone();
    closed.state = AttemptState::Dropped;
    Some(closed)
}

/// 사람에게 보이는 이름으로 옛 일을 다른 프로젝트에 붙이지 않는다.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Owner {
    Project(ProjectKey),
    LegacyWork(String),
}

impl From<&Work> for Owner {
    fn from(work: &Work) -> Self {
        match &work.project_id {
            Some(key) => Self::Project(key.clone()),
            None => Self::LegacyWork(work.id.clone()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Occupied {
    pub owner: Owner,
    pub place: Place,
}

/// 이미 할 수 있는 일만 넣는다. 의존성, 예산, dot 의 전송 간격은 부르는 쪽에서 본다.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Waiting {
    pub owner: Owner,
    pub place: Place,
    pub work_id: String,
    pub chunk_id: Option<String>,
    pub role: Role,
    /// 장부에 남은 말이나 앞 시도의 시각이다. 다시 켠 때로 바꾸지 않는다.
    pub since: i64,
    /// 한 프로젝트의 기존 처리 순서이다. 목록을 읽어 온 순서에 기대지 않는다.
    pub position: usize,
}

/// 지금 시작할 후보만 고른다 (#4641). 시도를 적을 때 같은 거래에서 상한을 다시 확인한다.
pub fn choose<'a>(
    waiting: &'a [Waiting],
    occupied: &[Occupied],
    limits: Limits,
) -> Vec<&'a Waiting> {
    let mut chosen = Vec::new();
    for place in [Place::Codex, Place::Kernel, Place::Dot] {
        let mut used = BTreeMap::new();
        let mut left = limits.for_place(place);
        for busy in occupied.iter().filter(|busy| busy.place == place) {
            left = left.saturating_sub(1);
            *used.entry(&busy.owner).or_insert(0usize) += 1;
        }
        if left == 0 {
            continue;
        }

        let mut queue: Vec<_> = waiting.iter().filter(|w| w.place == place).collect();
        queue.sort_unstable_by_key(|w| {
            (
                w.position,
                w.since,
                &w.owner,
                &w.work_id,
                &w.chunk_id,
                w.role as u8,
            )
        });
        let mut seen = BTreeSet::new();
        // 같은 프로젝트에서 k번째인 후보는 앞 k-1개가 이미 자리를 받았을 때만
        // 맨 앞이 된다. 그때의 사용 수를 붙이면 하나씩 고르고 다시 센 순서와 같다.
        let mut ranked = Vec::new();
        for w in queue {
            if !seen.insert((&w.work_id, &w.chunk_id, w.role as u8)) {
                continue;
            }
            let count = used.entry(&w.owner).or_default();
            ranked.push((*count, w));
            *count += 1;
        }
        ranked.sort_unstable_by_key(|(count, w)| (*count, w.since, &w.owner));
        chosen.extend(ranked.into_iter().take(left).map(|(_, w)| w));
    }
    chosen
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::akra_work::attempt::{LinkedBy, LinkedPull};
    use crate::domain::akra_work::pull_test_support::Fixture;

    fn owner(id: &str) -> Owner {
        Owner::Project(ProjectKey {
            id: id.into(),
            generation: 1,
        })
    }

    fn wait(id: &str, position: usize, since: i64, place: Place) -> Waiting {
        Waiting {
            owner: owner(id),
            place,
            work_id: format!("work-{id}"),
            chunk_id: Some(format!("chunk-{position}")),
            role: if place == Place::Codex {
                Role::Review
            } else {
                Role::Build
            },
            since,
            position,
        }
    }

    fn busy(id: &str, place: Place) -> Occupied {
        Occupied {
            owner: owner(id),
            place,
        }
    }

    #[test]
    fn ten_chunks_and_two_singles_each_get_one_in_every_arrival_order() {
        let large = (0..10)
            .rev()
            .map(|n| wait("a", n, 1, Place::Dot))
            .collect::<Vec<_>>();
        for b in 0..=10 {
            for c in 0..=11 {
                let mut waiting = large.clone();
                waiting.insert(b, wait("b", 0, 2, Place::Dot));
                waiting.insert(c, wait("c", 0, 2, Place::Dot));
                let got = choose(&waiting, &[], Limits::default());
                assert_eq!(
                    got.iter().map(|w| &w.owner).collect::<Vec<_>>(),
                    [&owner("a"), &owner("b"), &owner("c")]
                );
                assert_eq!(got[0].position, 0);
            }
        }
        let alone = choose(&large, &[], Limits::default());
        assert_eq!(
            alone.iter().map(|w| w.position).collect::<Vec<_>>(),
            [0, 1, 2]
        );
    }

    #[test]
    fn the_least_busy_goes_first_then_age_then_id_and_each_pick_counts() {
        let mut queue = vec![
            wait("a", 0, 1, Place::Codex),
            wait("b", 0, 9, Place::Codex),
            wait("c", 0, 6, Place::Codex),
            wait("c", 1, 1, Place::Codex),
        ];
        queue.push(queue[1].clone());
        let used = [busy("a", Place::Codex), busy("c", Place::Kernel)];
        let got = choose(
            &queue,
            &used,
            Limits {
                codex: 7,
                ..Limits::default()
            },
        );
        assert_eq!(got, [&queue[2], &queue[1], &queue[0], &queue[3]]);
    }

    #[test]
    fn a_batch_and_repeated_single_choices_have_the_same_order() {
        for a in 0..4 {
            for b in 0..4 {
                let mut held = vec![busy("a", Place::Dot); a];
                held.extend(vec![busy("b", Place::Dot); b]);
                let mut queue = Vec::new();
                for id in ["c", "a", "b"] {
                    for pos in (0..4).rev() {
                        queue.push(wait(id, pos, ((pos + a) % 3) as i64, Place::Dot));
                    }
                }
                let limits = Limits {
                    dot: held.len() + queue.len(),
                    ..Limits::default()
                };
                for next in choose(&queue.clone(), &held, limits) {
                    let one = Limits {
                        dot: held.len() + 1,
                        ..limits
                    };
                    assert_eq!(choose(&queue, &held, one), [next]);
                    held.push(Occupied {
                        owner: next.owner.clone(),
                        place: next.place,
                    });
                    queue.retain(|w| w != next);
                }
                assert!(queue.is_empty());
            }
        }
    }

    #[test]
    fn short_newcomers_cannot_displace_an_old_waiter_after_its_last_job_ends() {
        for seed in 0..24 {
            let mut waiting = vec![wait("old", 1, 0, Place::Kernel)];
            for tick in 1..=12 {
                waiting.push(wait(&format!("next-{tick}"), 0, tick, Place::Kernel));
                let len = waiting.len();
                waiting.rotate_left((seed + tick as usize) % len);
                // 앞 일은 아홉 번째에 끝난다. 새로 뽑힌 짧은 일은 매번 다음 차례 전에 끝난다.
                let used = if tick < 9 {
                    vec![busy("old", Place::Kernel)]
                } else {
                    vec![]
                };
                let limits = Limits {
                    kernel: used.len() + 1,
                    ..Limits::default()
                };
                let first = choose(&waiting, &used, limits)[0];
                assert_eq!(first.owner == owner("old"), tick == 9);
                let done = first.work_id.clone();
                waiting.retain(|w| w.work_id != done);
            }
        }
    }

    #[test]
    fn a_full_or_reduced_limit_only_stops_new_starts_of_its_own_kind() {
        let queue = [Place::Kernel, Place::Dot, Place::Codex].map(|p| wait("p", 1, 20, p));
        let held = [busy("x", Place::Kernel), busy("y", Place::Kernel)];
        let limits = Limits {
            codex: 1,
            kernel: 1,
            dot: 0,
        };
        assert_eq!(choose(&queue, &held, limits), [&queue[2]]);
        assert_eq!(
            choose(&queue, &held, Limits::default()),
            [&queue[2], &queue[1]]
        );
        assert_eq!(choose(&queue, &[], limits), [&queue[2], &queue[0]]);
    }

    #[test]
    fn no_name_or_previous_generation_joins_two_owners() {
        let mut work = Fixture::new().work;
        let old = Owner::from(&work);
        work.id.push('2');
        assert_ne!(old, Owner::from(&work));
        work.project_id = Some(ProjectKey {
            id: "p".into(),
            generation: 2,
        });
        assert_ne!(owner("p"), Owner::from(&work));
    }

    #[test]
    fn an_unsent_deferred_reservation_has_no_place_and_is_not_closed() {
        let mut a = Fixture::new().attempt;
        a.throw = None;
        a.engine = Engine::Codex;
        for (role, place) in [(Role::Plan, Place::Codex), (Role::Build, Place::Kernel)] {
            a.role = role;
            a.state = AttemptState::Deferred;
            assert!(!a.state.is_closed());
            assert_eq!(Place::held_by(&a), None);
            assert_eq!(
                stop_change(&a, Execution::NotSent).unwrap().state,
                AttemptState::Dropped
            );
            a.state = AttemptState::Sending;
            assert_eq!(Place::held_by(&a), Some(place));
        }
    }

    #[test]
    fn each_unconfirmed_call_takes_one_place_until_the_result() {
        let mut a = Fixture::new().attempt;
        a.throw = None;
        a.engine = Engine::Codex;
        for state in [AttemptState::Sending, AttemptState::Thrown] {
            a.state = state;
            for role in [
                Role::Plan,
                Role::Split,
                Role::Review,
                Role::Read,
                Role::Explore,
                Role::Research,
            ] {
                a.role = role;
                assert_eq!(Place::held_by(&a), Some(Place::Codex));
                a.engine = Engine::Dot;
                assert_eq!(Place::held_by(&a), Some(Place::Dot));
                a.engine = Engine::Codex;
            }
            a.role = Role::Build;
            assert_eq!(Place::held_by(&a), Some(Place::Kernel));
        }
        for state in [
            AttemptState::Looking,
            AttemptState::Passed,
            AttemptState::Dropped,
            AttemptState::Failed,
        ] {
            a.state = state;
            assert_eq!(Place::held_by(&a), None);
        }
    }

    #[test]
    fn stopping_work_cannot_free_the_last_place_without_evidence_for_its_attempt() {
        let mut a = Fixture::new().attempt;
        a.engine = Engine::Codex;
        a.throw = None;
        let limits = Limits {
            kernel: 1,
            codex: 1,
            dot: 1,
        };
        for (role, place) in [(Role::Build, Place::Kernel), (Role::Plan, Place::Codex)] {
            a.role = role;
            let queue = [wait("b", 0, 2, place)];
            for (state, evidence) in [
                (AttemptState::Sending, Execution::Unknown),
                (AttemptState::Thrown, Execution::Running),
            ] {
                a.state = state;
                // 일만 멈춘 뒤 장부를 다시 연다. 시도는 바꾸지 않는다.
                assert!(stop_change(&a, evidence).is_none());
                let held = busy("a", Place::held_by(&a).unwrap());
                assert!(choose(&queue, &[held], limits).is_empty());
                let ended = stop_change(&a, Execution::Finished).unwrap();
                assert_eq!(ended.id, a.id);
                assert_eq!(Place::held_by(&ended), None);
                assert_eq!(choose(&queue, &[], limits), [&queue[0]]);
            }
            a.state = AttemptState::Sending;
            let unsent = stop_change(&a, Execution::NotSent).unwrap();
            assert_eq!(Place::held_by(&unsent), None);
        }
        let dot = Fixture::new().attempt;
        let stopped = stop_change(&dot, Execution::Unknown).unwrap();
        assert_eq!(Place::held_by(&stopped), None);
    }

    #[test]
    fn a_dot_place_tracks_waiting_for_the_result_and_not_the_wall_clock() {
        let f = Fixture::new();
        let mut a = f.attempt;
        assert_eq!(Place::held_by(&a), Some(Place::Dot));
        a.observation.get_or_insert_default().deadlines_seen = DOT_DEADLINES.len() as u8;
        assert_eq!(Place::held_by(&a), None);
        a.state = AttemptState::Again;
        assert_eq!(Place::held_by(&a), Some(Place::Dot));
        a.linked = Some(LinkedPull {
            pull: f.pull.pull,
            linked_by: LinkedBy::Person,
        });
        a.state = AttemptState::Looking;
        assert_eq!(Place::held_by(&a), Some(Place::Dot));
        for state in [
            AttemptState::Passed,
            AttemptState::Dropped,
            AttemptState::Moved,
            AttemptState::Failed,
        ] {
            a.state = state;
            assert_eq!(Place::held_by(&a), None);
        }
    }
}
