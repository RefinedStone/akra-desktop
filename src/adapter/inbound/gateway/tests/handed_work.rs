//! 일 조각이 실제 프로토콜로 실제 저장소 kernel 에 가고, 양쪽이 다시 시작해도 하나로 남는다 (plan 65 C5, #4450).
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use super::*;
use crate::application::port::outbound::akra_work_kernel_port::{
    AkraWorkHandOver, AkraWorkKernelPort, HandOverOutcome, KernelWork,
};
use crate::application::port::outbound::kernel_gateway_port::{
    KernelGatewayPort, KernelGatewayReply,
};
use crate::composition::akra_work_kernel::AkraWorkKernelAdapter;
use crate::composition::kernel_command_execution::build_with_gateway;
use crate::composition::repository_kernel::RepositoryKernelRegistry;
use crate::domain::akra_work::WorkRepository;

/// 요청마다 새로 붙는 프로세스 안의 Gateway 이다.
struct Gateway {
    kernels: Arc<RepositoryKernelRegistry>,
    workspace: String,
    runtime: tokio::runtime::Handle,
    /// kernel 이 처리한 뒤에 답을 잃는다.
    loses_reply: AtomicBool,
    /// Gateway 가 꺼져 있다.
    stopped: AtomicBool,
}

impl KernelGatewayPort for Gateway {
    fn request(&self, method: &str, params: Value, wait: bool) -> Result<KernelGatewayReply> {
        if self.stopped.load(Ordering::Relaxed) {
            return Ok(KernelGatewayReply::NoGateway);
        }
        let reply = self.runtime.block_on(async {
            let mut client = connect_kernel_client(self.kernels.clone()).await;
            crate::adapter::outbound::gateway_kernel_client::request_over_socket(
                &mut client,
                &self.workspace,
                "akra-work",
                method,
                params,
                wait,
            )
            .await
        })?;
        anyhow::ensure!(
            !self.loses_reply.swap(false, Ordering::Relaxed),
            "connection lost after send"
        );
        Ok(reply)
    }
}

fn start(workspace: &str) -> (Arc<Gateway>, AkraWorkKernelAdapter) {
    let gateway = Arc::new(Gateway {
        kernels: Arc::new(RepositoryKernelRegistry::default()),
        workspace: workspace.to_owned(),
        runtime: tokio::runtime::Handle::current(),
        loses_reply: AtomicBool::new(false),
        stopped: AtomicBool::new(false),
    });
    let connected = gateway.clone();
    let adapter = AkraWorkKernelAdapter::connected_by(Box::new(move |workspace| {
        build_with_gateway(
            Path::new(workspace),
            "akra-work",
            Some(connected.clone() as Arc<dyn KernelGatewayPort>),
        )
    }));
    (gateway, adapter)
}

/// 화면이 읽는 장부에는 맡긴 일의 글이 그대로 있다.
fn tasks(workspace: &str) -> usize {
    crate::composition::planning_task_list::query(workspace)
        .unwrap()
        .tasks
        .iter()
        .filter(|task| task.fields.title == "Add the export button")
        .filter(|task| {
            let text = task.fields.description.as_deref().unwrap();
            text.contains("Write the button that saves the list as CSV.")
        })
        .count()
}

#[tokio::test(flavor = "multi_thread")]
async fn one_attempt_stays_one_task_through_lost_replies_and_restarts() {
    let folder = KernelTestFolder::new("handed-work");
    let workspace = folder
        .path
        .canonicalize()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    for args in [
        &["init", "-q", "-b", "dev"][..],
        &["config", "akra.parallelIntegrationBranch", "dev"],
    ] {
        assert!(
            crate::test_utils::git_command()
                .current_dir(&workspace)
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    }
    let repository = WorkRepository {
        id: "R_1".into(),
        workspace: workspace.clone().into(),
        base_branch: "dev".into(),
    };
    let (gateway, adapter) = start(&workspace);

    tokio::task::spawn_blocking(move || {
        let hand_over = |adapter: &AkraWorkKernelAdapter, repository: &WorkRepository, attempt| {
            adapter.hand_over(AkraWorkHandOver {
                cancel: &std::sync::atomic::AtomicBool::new(false),
                attempt_id: attempt,
                repository,
                title: "Add the export button",
                task: "Write the button that saves the list as CSV.",
                start_commit_sha: None,
                seen_projects: &["p-other".into()],
                granted_projects: &[],
            })
        };
        assert_eq!(
            adapter.look(&repository, "attempt-1").unwrap(),
            KernelWork::NotKnown
        );

        gateway.loses_reply.store(true, Ordering::Relaxed);
        assert!(matches!(
            hand_over(&adapter, &repository, "attempt-1"),
            HandOverOutcome::Unknown { .. }
        ));
        assert_eq!(
            hand_over(&adapter, &repository, "attempt-1"),
            HandOverOutcome::Accepted
        );
        assert_eq!(tasks(&workspace), 1);

        // kernel 과 Gateway 가 함께 다시 시작한다.
        gateway.kernels.shutdown();
        let (gateway, adapter) = start(&workspace);
        assert_eq!(
            adapter.look(&repository, "attempt-1").unwrap(),
            KernelWork::Waiting
        );
        assert_eq!(
            hand_over(&adapter, &repository, "attempt-1"),
            HandOverOutcome::Accepted
        );
        assert_eq!(tasks(&workspace), 1);

        // kernel 이 거절한 요청은 아무것도 남기지 않는다.
        let elsewhere = WorkRepository {
            base_branch: "main".into(),
            ..repository.clone()
        };
        assert!(matches!(
            hand_over(&adapter, &elsewhere, "attempt-2"),
            HandOverOutcome::Refused { reason, .. } if reason == "base_branch_mismatch"
        ));

        // Gateway 가 꺼져 있으면 새 일은 받았는지 모르고, 이미 맡긴 일은 장부에서 읽는다.
        gateway.kernels.shutdown();
        gateway.stopped.store(true, Ordering::Relaxed);
        assert!(matches!(
            hand_over(&adapter, &repository, "attempt-2"),
            HandOverOutcome::Unknown { .. }
        ));
        assert_eq!(
            hand_over(&adapter, &repository, "attempt-1"),
            HandOverOutcome::Accepted
        );
        assert_eq!(tasks(&workspace), 1);
    })
    .await
    .unwrap();
}
