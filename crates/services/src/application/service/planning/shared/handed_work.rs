//! 맡긴 일의 글은 그 일을 맡은 작업자만 받는다 (#4713). 다른 프로젝트를 본 봇이 쓴 글이기 때문이다.
use crate::application::port::outbound::planning_task_repository_port::{
    PlanningTaskAuthoritySnapshot, PlanningTaskRepositoryPort,
};
use anyhow::Result;

/// 봇에게 줄 장부에서 맡긴 일의 줄을 통째로 뺀다. 제목도 그 봇이 쓴 글이다. 맡긴 일은 장부와 함께 등록되므로,
/// `snapshot` 을 읽은 뒤에 부르면 빠지는 것이 없다. 맡긴 일인지 읽지 못하면 오류이고, 그때는 아무것도 주지 않는다.
pub(crate) fn remove_handed_work(
    repository: &dyn PlanningTaskRepositoryPort,
    workspace_directory: &str,
    snapshot: &mut PlanningTaskAuthoritySnapshot,
) -> Result<()> {
    let handed = repository.handed_task_ids(workspace_directory)?;
    let ordinary = |task_id: &str| !handed.contains(task_id);
    let tasks = &mut snapshot.task_authority.tasks;
    tasks.retain(|task| ordinary(&task.id));
    let queue = &mut snapshot.queue_projection;
    queue.active_tasks.retain(|task| ordinary(&task.task_id));
    queue.proposed_tasks.retain(|task| ordinary(&task.task_id));
    queue.skipped_tasks.retain(|task| ordinary(&task.task_id));
    let head = queue.next_task.as_ref();
    if head.is_some_and(|head| !ordinary(&head.task_id)) {
        queue.next_task = queue.active_tasks.first().cloned();
    }
    Ok(())
}
