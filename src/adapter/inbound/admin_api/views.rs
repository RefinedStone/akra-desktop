/*
 * views.rs는 Askama template boundary다.
 * handler는 application service에서 read model을 미리 로드하고, 이 struct들은 admin template 파일이 접근할 수 있는
 * 변수 목록을 compile-time contract로 고정한다. template은 service나 filesystem을 직접 호출하지 못하므로,
 * 화면에 필요한 planning state는 여기 필드로 드러난 값 안에서만 렌더링된다.
 */
use askama::Template;

use super::akra_dashboard::AkraAdminDashboardView;
use crate::application::port::inbound::app_server_prompt_log_query_port::{
    AppServerPromptInputRecord, AppServerPromptInteractionRecord, AppServerPromptOutputRecord,
};
use crate::application::port::inbound::parallel_agent_profile_port::ParallelAgentProfileConfig;
use crate::application::port::inbound::planning_admin_port::{
    PlanningAdminManagementView, PlanningAdminOverview, PlanningAdminSessionView,
};
use crate::application::port::inbound::review_center_query_port::{
    ReviewCenterHistoryEntry, ReviewCenterInboxItem, ReviewCenterThreadProjection,
};

#[derive(Template)]
#[template(path = "admin/akra_dashboard.html")]
pub(super) struct AkraDashboardTemplate {
    pub(super) page_title: String,
    pub(super) current_nav: &'static str,
    pub(super) workspace_dir: String,
    pub(super) csrf_token: String,
    pub(super) notice: Option<String>,
    pub(super) dashboard: AkraAdminDashboardView,
    pub(super) polling_interval_ms: u64,
}

#[derive(Template)]
#[template(path = "admin/akra_metrics.html")]
pub(super) struct AkraMetricsTemplate {
    pub(super) page_title: String,
    pub(super) current_nav: &'static str,
    pub(super) workspace_dir: String,
    pub(super) csrf_token: String,
    pub(super) notice: Option<String>,
    pub(super) dashboard: AkraAdminDashboardView,
}

// dashboard는 read-only workspace status 화면이라 overview bundle만 받고 editable management/session state는 받지 않는다.
#[derive(Template)]
#[template(path = "admin/dashboard.html")]
pub(super) struct DashboardTemplate {
    // shared layout identity와 nav marker를 모든 admin page가 반복해 같은 base shell 위에서 현재 위치를 표시한다.
    pub(super) page_title: String,
    pub(super) current_nav: &'static str,
    // browser form은 TUI process state를 상속하지 않으므로 workspace와 CSRF context를 각 page context에 명시한다.
    pub(super) workspace_dir: String,
    pub(super) csrf_token: String,
    // notice는 redirect flash channel이다. None이면 template이 alert region 전체를 생략할 수 있다.
    pub(super) notice: Option<String>,
    // overview는 landing page가 필요한 runtime, queue, doctor, direction summary를 하나의 projection으로 운반한다.
    pub(super) overview: PlanningAdminOverview,
}

// directions page는 workspace health와 editable direction/task management bundle을 함께 보여준다.
#[derive(Template)]
#[template(path = "admin/directions.html")]
pub(super) struct DirectionsTemplate {
    pub(super) page_title: String,
    pub(super) current_nav: &'static str,
    pub(super) workspace_dir: String,
    pub(super) csrf_token: String,
    pub(super) notice: Option<String>,
    pub(super) direction_upsert_path: &'static str,
    pub(super) direction_delete_path: &'static str,
    pub(super) draft_surface_token: Option<&'static str>,
    // direction edit 중에도 validation/runtime 영향이 보이도록 editing table 옆에 overview를 유지한다.
    pub(super) overview: PlanningAdminOverview,
    // management는 page-wide read model이다. direction form도 task/direction cross reference를 같은 projection에서 가져와야 한다.
    pub(super) management: PlanningAdminManagementView,
}

// tasks page는 같은 management bundle을 쓰되 accepted/proposed/skipped task authority를 중심으로 렌더링한다.
#[derive(Template)]
#[template(path = "admin/tasks.html")]
pub(super) struct TasksTemplate {
    pub(super) page_title: String,
    pub(super) current_nav: &'static str,
    pub(super) workspace_dir: String,
    pub(super) csrf_token: String,
    pub(super) notice: Option<String>,
    pub(super) task_upsert_path: &'static str,
    pub(super) task_delete_path: &'static str,
    // task edit은 follow-up execution에 직접 영향을 주므로 queue/runtime summary를 task page에도 남긴다.
    pub(super) overview: PlanningAdminOverview,
    // task edit form은 direction choice가 필요하므로 task-only DTO를 쓰면 template-side lookup이 생긴다.
    pub(super) management: PlanningAdminManagementView,
}

// controls page는 reset/reload/doctor 같은 workspace-level action을 노출하고 무거운 editing bundle은 받지 않는다.
#[derive(Template)]
#[template(path = "admin/controls.html")]
pub(super) struct ControlsTemplate {
    pub(super) page_title: String,
    pub(super) current_nav: &'static str,
    pub(super) workspace_dir: String,
    pub(super) csrf_token: String,
    pub(super) notice: Option<String>,
    // button availability, destructive-action context, current runtime 설명에는 overview projection만 있으면 충분하다.
    pub(super) overview: PlanningAdminOverview,
    pub(super) agent_profile_config: ParallelAgentProfileConfig,
    pub(super) agent_profile_config_json: String,
}

// reviews page는 shared review-center projection을 그대로 읽어 inbox/history를 보여주는 read-only operator surface다.
#[derive(Template)]
#[template(path = "admin/reviews.html")]
pub(super) struct ReviewsTemplate {
    pub(super) page_title: String,
    pub(super) current_nav: &'static str,
    pub(super) workspace_dir: String,
    pub(super) csrf_token: String,
    pub(super) notice: Option<String>,
    pub(super) current_thread_id: Option<String>,
    pub(super) current_thread_reviews: Vec<ReviewCenterThreadProjection>,
    pub(super) inbox: Vec<ReviewCenterInboxItem>,
    pub(super) history: Vec<ReviewCenterHistoryEntry>,
}

#[derive(Debug, Clone)]
pub(super) struct AppServerPromptLogView {
    pub(super) logging_enabled: bool,
    pub(super) records: Vec<AppServerPromptInteractionView>,
    pub(super) total_count: usize,
    pub(super) main_count: usize,
    pub(super) worker_count: usize,
    pub(super) failure_count: usize,
}

impl AppServerPromptLogView {
    pub(super) fn from_records(
        records: Vec<AppServerPromptInteractionRecord>,
        logging_enabled: bool,
    ) -> Self {
        let total_count = records.len();
        let main_count = records
            .iter()
            .filter(|record| record.session_kind == "main")
            .count();
        let worker_count = records
            .iter()
            .filter(|record| record.session_kind != "main")
            .count();
        let failure_count = records
            .iter()
            .filter(|record| record.status == "failed")
            .count();
        Self {
            logging_enabled,
            records: records
                .into_iter()
                .map(AppServerPromptInteractionView::from_record)
                .collect(),
            total_count,
            main_count,
            worker_count,
            failure_count,
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct AppServerPromptInteractionView {
    pub(super) sequence: i64,
    pub(super) interaction_id: String,
    pub(super) session_kind: String,
    pub(super) operation: String,
    pub(super) status: String,
    pub(super) status_class: String,
    pub(super) workspace_dir: String,
    pub(super) thread_id: String,
    pub(super) turn_id: String,
    pub(super) service_name: String,
    pub(super) model: String,
    pub(super) reasoning_effort: String,
    pub(super) developer_instructions: Option<String>,
    pub(super) input_items: Vec<AppServerPromptInputView>,
    pub(super) output_items: Vec<AppServerPromptOutputView>,
    pub(super) error_message: Option<String>,
    pub(super) started_at: String,
    pub(super) completed_at: String,
    pub(super) input_chars: usize,
    pub(super) output_chars: usize,
    pub(super) filter_text: String,
}

impl AppServerPromptInteractionView {
    fn from_record(record: AppServerPromptInteractionRecord) -> Self {
        let input_chars = record.input_chars();
        let output_chars = record.output_chars();
        let thread_id = record.thread_id.unwrap_or_else(|| "none".to_string());
        let turn_id = record.turn_id.unwrap_or_else(|| "none".to_string());
        let service_name = record
            .service_name
            .unwrap_or_else(|| "main session".to_string());
        let model = record.model.unwrap_or_else(|| "default".to_string());
        let reasoning_effort = record
            .reasoning_effort
            .unwrap_or_else(|| "default".to_string());
        let filter_text = format!(
            "{} {} {} {} {} {} {}",
            record.session_kind,
            record.operation,
            record.status,
            record.workspace_dir,
            thread_id,
            turn_id,
            service_name
        );
        Self {
            sequence: record.sequence,
            interaction_id: record.interaction_id,
            session_kind: record.session_kind,
            operation: record.operation,
            status_class: record.status.clone(),
            status: record.status,
            workspace_dir: record.workspace_dir,
            thread_id,
            turn_id,
            service_name,
            model,
            reasoning_effort,
            developer_instructions: record.developer_instructions,
            input_items: record
                .input_items
                .into_iter()
                .map(AppServerPromptInputView::from_record)
                .collect(),
            output_items: record
                .output_items
                .into_iter()
                .map(AppServerPromptOutputView::from_record)
                .collect(),
            error_message: record.error_message,
            started_at: record.started_at,
            completed_at: record.completed_at,
            input_chars,
            output_chars,
            filter_text,
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct AppServerPromptInputView {
    pub(super) kind: String,
    pub(super) label: String,
    pub(super) content: String,
    pub(super) char_count: usize,
}

impl AppServerPromptInputView {
    fn from_record(record: AppServerPromptInputRecord) -> Self {
        let char_count = record.content.chars().count();
        Self {
            kind: record.kind,
            label: record.label,
            content: record.content,
            char_count,
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct AppServerPromptOutputView {
    pub(super) item_id: String,
    pub(super) phase: String,
    pub(super) text: String,
    pub(super) char_count: usize,
}

impl AppServerPromptOutputView {
    fn from_record(record: AppServerPromptOutputRecord) -> Self {
        let char_count = record.text.chars().count();
        Self {
            item_id: record.item_id,
            phase: record.phase.unwrap_or_else(|| "default".to_string()),
            text: record.text,
            char_count,
        }
    }
}

#[derive(Template)]
#[template(path = "admin/app_server_prompts.html")]
pub(super) struct AppServerPromptsTemplate {
    pub(super) page_title: String,
    pub(super) current_nav: &'static str,
    pub(super) workspace_dir: String,
    pub(super) csrf_token: String,
    pub(super) notice: Option<String>,
    pub(super) prompt_log: AppServerPromptLogView,
}

#[derive(Debug, Clone)]
pub(super) struct EditorActionPaths {
    pub(super) save: String,
    pub(super) validate: String,
    pub(super) promote: String,
}

// editor는 session-scoped 화면이다. draft file, validation, queue preview, active file state가 하나의 read model로 이동한다.
#[derive(Template)]
#[template(path = "admin/editor.html")]
pub(super) struct EditorTemplate {
    pub(super) page_title: String,
    pub(super) current_nav: &'static str,
    pub(super) workspace_dir: String,
    pub(super) csrf_token: String,
    pub(super) notice: Option<String>,
    pub(super) editor_surface_token: Option<&'static str>,
    // mutation path는 session title/path copy와 달리 adapter가 encode한 route string을 넘겨 template이 raw draft name을 다시 조립하지 않게 한다.
    pub(super) action_paths: EditorActionPaths,
    // session view를 통째로 넘겨 template이 active file, validation, queue preview를 얻기 위해 service를 다시 부르지 않게 한다.
    pub(super) session: PlanningAdminSessionView,
}

#[cfg(test)]
mod tests {
    use super::AppServerPromptLogView;
    use crate::application::port::outbound::app_server_prompt_log_port::{
        AppServerPromptInputRecord, AppServerPromptInteractionRecord, AppServerPromptOutputRecord,
    };

    #[test]
    fn prompt_log_view_counts_session_kinds_failures_and_character_totals() {
        let view = AppServerPromptLogView::from_records(
            vec![
                prompt_record(
                    10,
                    "main",
                    "turn",
                    "completed",
                    Some("thread-main"),
                    Some("turn-1"),
                    Some("conversation"),
                )
                .with_input("prompt", "operator", "안녕")
                .with_output("assistant", Some("final"), "hello")
                .build(),
                prompt_record(11, "worker", "repair", "failed", None, None, None)
                    .with_input("developer", "instructions", "fix")
                    .with_output("notice", None, "실패")
                    .with_error("worker timeout")
                    .build(),
            ],
            true,
        );

        assert_eq!(view.total_count, 2);
        assert_eq!(view.main_count, 1);
        assert_eq!(view.worker_count, 1);
        assert_eq!(view.failure_count, 1);

        let main = &view.records[0];
        assert_eq!(main.thread_id, "thread-main");
        assert_eq!(main.turn_id, "turn-1");
        assert_eq!(main.service_name, "conversation");
        assert_eq!(main.model, "default");
        assert_eq!(main.reasoning_effort, "default");
        assert_eq!(main.input_chars, 2);
        assert_eq!(main.output_chars, 5);
        assert_eq!(main.input_items[0].char_count, 2);
        assert_eq!(main.output_items[0].char_count, 5);
        assert_eq!(main.output_items[0].phase, "final");

        let worker = &view.records[1];
        assert_eq!(worker.thread_id, "none");
        assert_eq!(worker.turn_id, "none");
        assert_eq!(worker.service_name, "main session");
        assert_eq!(worker.status_class, "failed");
        assert_eq!(worker.error_message.as_deref(), Some("worker timeout"));
        assert_eq!(worker.output_items[0].phase, "default");
        assert!(
            worker
                .filter_text
                .contains("worker repair failed /workspace none none main session")
        );
    }

    #[test]
    fn prompt_log_view_handles_empty_records() {
        let view = AppServerPromptLogView::from_records(Vec::new(), false);
        assert!(!view.logging_enabled);

        assert!(view.records.is_empty());
        assert_eq!(view.total_count, 0);
        assert_eq!(view.main_count, 0);
        assert_eq!(view.worker_count, 0);
        assert_eq!(view.failure_count, 0);
    }

    fn prompt_record(
        sequence: i64,
        session_kind: &str,
        operation: &str,
        status: &str,
        thread_id: Option<&str>,
        turn_id: Option<&str>,
        service_name: Option<&str>,
    ) -> PromptRecordBuilder {
        PromptRecordBuilder {
            record: AppServerPromptInteractionRecord {
                sequence,
                interaction_id: format!("interaction-{sequence}"),
                session_kind: session_kind.to_string(),
                operation: operation.to_string(),
                status: status.to_string(),
                workspace_dir: "/workspace".to_string(),
                thread_id: thread_id.map(str::to_string),
                turn_id: turn_id.map(str::to_string),
                service_name: service_name.map(str::to_string),
                model: None,
                reasoning_effort: None,
                developer_instructions: None,
                input_items: Vec::new(),
                output_items: Vec::new(),
                error_message: None,
                started_at: "2026-05-23T00:00:00Z".to_string(),
                completed_at: "2026-05-23T00:00:01Z".to_string(),
            },
        }
    }

    struct PromptRecordBuilder {
        record: AppServerPromptInteractionRecord,
    }

    impl PromptRecordBuilder {
        fn with_input(mut self, kind: &str, label: &str, content: &str) -> Self {
            self.record
                .input_items
                .push(AppServerPromptInputRecord::new(kind, label, content));
            self
        }

        fn with_output(mut self, item_id: &str, phase: Option<&str>, text: &str) -> Self {
            self.record
                .output_items
                .push(AppServerPromptOutputRecord::new(
                    item_id,
                    phase.map(str::to_string),
                    text,
                ));
            self
        }

        fn with_error(mut self, error: &str) -> Self {
            self.record.error_message = Some(error.to_string());
            self
        }

        fn build(self) -> AppServerPromptInteractionRecord {
            self.record
        }
    }
}
