use super::*;
use crate::application::port::outbound::parallel_mode_runtime_port::ParallelModeRuntimePort;
use crate::application::service::parallel_mode::distributor::ParallelModeDistributorQueueRecord;
use std::path::Path;

/*
테스트용 loader는 파일 미러에서 queue record를 다시 읽어 restart/recovery 시나리오를
검증한다. production flow는 planning authority projection을 우선하지만, 파일 mirror가 깨지지
않고 order를 보존하는지 확인하려면 이 경로가 필요하다.
*/
pub(crate) fn load_distributor_queue_records(
    runtime: &dyn ParallelModeRuntimePort,
    pool_root: &Path,
) -> Vec<ParallelModeDistributorQueueRecord> {
    let Ok(entries) =
        runtime.read_runtime_mirror_directory(pool_root, distributor_queue_relative_root())
    else {
        // mirror directory가 없다는 것은 아직 distributor queue가 생성되지 않았다는 정상 상태다.
        return Vec::new();
    };

    /*
     * test loader는 corrupt entry를 hard fail하지 않고 건너뛴다. production source는
     * planning authority projection이므로, mirror 검증은 읽을 수 있는 record의 order와 content를 보는 데 집중한다.
     */
    let mut records = entries
        .into_iter()
        .filter(|(path, _)| path.extension().and_then(|ext| ext.to_str()) == Some("json"))
        .filter_map(|(_, content)| {
            serde_json::from_str::<ParallelModeDistributorQueueRecord>(&content).ok()
        })
        .collect::<Vec<_>>();
    // enqueue timestamp를 primary key로, queue item id를 tie breaker로 써 restart 후 display order를 안정화한다.
    records.sort_by(|left, right| {
        left.enqueued_at
            .cmp(&right.enqueued_at)
            .then_with(|| left.queue_item_id.cmp(&right.queue_item_id))
    });
    records
}
