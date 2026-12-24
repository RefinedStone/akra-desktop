/*
SQLite planning authority adapter가 application port의 snapshot 계약을 실제 DB 저장소 위에서도
지키는지 검증한다. service 계층은 `PlanningTaskRepositoryPort`만 보므로, 테스트는 concrete adapter를
포트 메서드로 호출해 task authority 문서와 queue projection의 동시 round-trip을 고정한다.
*/
use super::test_support::*;
use crate::adapter::outbound::db::SqlitePlanningAuthorityAdapter;

mod task_acceptance;
mod task_evidence {
    mod delivery {
        mod attention;
    }
    mod maintenance;
    mod preview;
}
