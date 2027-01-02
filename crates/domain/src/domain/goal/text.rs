//! 목표의 까닭, 기록, 명령 오류와 ChatGPT 턴의 오류의 글이다 (plan 60 §4.3).
//! 목표는 글을 DB 에 저장하고, 몇 곳은 저장한 글을 비교해 동작을 정한다. 그래서 `stored` 의 한국어는 고치지 않는다.
//! 클라이언트에는 저장한 글에서 찾은 code, 값, 영어를 보낸다. 옛 기록에도 code 가 붙는다.
use std::collections::HashMap;
use std::sync::LazyLock;

use serde::Serialize;

use crate::domain::kernel_text::{filled, kernel_texts};

kernel_texts! {
    pub enum GoalText {
        CapacitySettingUnverified => "Check the settings of the host.",
        CapacityOutOfRange => "A limit must be a whole number from 1 to 1024.",
        CapacityStoreUnverified => "Check the store of the host.",
        CapacityHostChanged => "The host changed · Check again",
        CapacityLimitUnverified => "Check the limit settings.",
        CapacityChangedElsewhere => "This was changed in another window. Check the state of the host again.",
        CapacityOrder => "Set the limits in this order: conversation ≤ ADE ≤ host.",
        CapacityRequestInvalid => "Check the host control request.",
        CapacityHostReplaced => "The host changed.",
        CapacityHostMissing => "Check the host.",
        TurnAccountUnverifiedNotSent => "The account that runs the goal could not be verified · Not sent",
        TurnAccountUnverified => "The account that runs the goal could not be verified",
        TurnAccountNotSaved => "The account that runs the goal could not be saved · Not sent",
        TurnNotReady => "{} · Not sent ({})",
        TurnSendNotStarted => "No record that the sending started · Confirmed as not sent",
        TurnTimedOut => "The time limit for the check was reached · It is not known whether the external run of the request ended",
        TurnNoTunnelLease => "Akra could not verify the Tunnel execution lease. Nothing was sent.",
        NoToolHost => "No tools",
        StoreUnavailable => "The goal store is not available.",
        AccountChecked => "The ChatGPT account is confirmed",
        LoginRequired => "Sign in to ChatGPT",
        AccountMismatch => "This is not the account that the goal started with",
        AccountUnverified => "Akra cannot confirm the account that the goal started with",
        DriverUnavailable => "Not connected to the ChatGPT web runner",
        ManualWindow => "Close the manual ChatGPT window, then try again",
        Challenge => "ChatGPT needs a browser check",
        ConflictAccount => "Check the account that the goal started with · Automatic sending is on hold",
        ConflictConversation => "The ChatGPT conversation does not match · Automatic sending is on hold",
        ConflictHost => "The tool host changed or has no connection record · Automatic sending is on hold",
        ConflictTurn => "The latest request changed · Automatic sending is on hold",
        ReportIncomplete => "The final report still has conditions that are not met",
        StepFirst => "Prerequisites checked · {} runs first",
        StepHeld => "Current step on hold · An independent step runs first",
        DecisionNeeded => "Your decision is needed · The current step continues after your answer",
        CheckExternalEnd => "Check that the external run ended",
        SameCheckpoint => "Same checkpoint after the continuation · Check the progress",
        ContinuationIncomplete => "Not complete after the automatic continuation · Check it yourself",
        CheckRoomAndWork => "Check the conversation, the tools, and the remaining work",
        PlanWaiting => "Waiting for the plan",
        GoalAdded => "Goal added",
        OtherTurnFirst => "Not sent, because another turn started first · Akra checks again",
        AttemptSaved => "Attempt {} · {} · Intent to send saved",
        IndependentStepDone => "Independent step complete · Decide on the step on hold",
        AllUserConfirmedFiles => "Complete, including unreadable file criteria confirmed by the user, not Akra",
        StepUserConfirmedFiles => "Unreadable file criteria confirmed by the user, not Akra · Waiting for the next step",
        AllVerified => "All completion criteria are verified",
        StepVerified => "Verification passed · Waiting for the next step",
        DriverRecordMissing => "The runner has no record of the request · Send result unknown",
        DeliveryUnknown => "Send result unknown · Check the existing request",
        StopUnconfirmed => "No confirmation of the stop · Check the external run",
        StoppedByUser => "You stopped this request",
        RateLimited => "Usage limit · Waiting for the retry time",
        PreviousEndUnknown => "The end of the previous run is not confirmed · Automatic sending is on hold",
        ToolApprovalWait => "Waiting for a tool approval",
        OldPageAnswer => "An answer from an earlier page view arrived · Checking the latest state",
        EndRecorded => "End recorded · Waiting for the verification",
        TunnelLost => "The Tunnel of this computer is disconnected · Checking the existing request",
        PageLost => "The page is disconnected · Checking the existing request",
        RecheckAccountPage => "Waiting to check the original account and page again",
        DeliveryWait => "Waiting for the send confirmation · Checking the existing request",
        PageObservationWait => "Waiting for a new page reading · Checking the same request again",
        ToolsActive => "Checking the tool work",
        UserActionWait => "Waiting for your action",
        Stalled => "Progress may be stopped · Checking the same request again",
        Observing => "Watching the answer",
        ObservingWithoutTools => "Watching the answer · Tool records are not available",
        NotSentDraft => "Not sent · A draft is still in the ChatGPT input box. Check it, then try again",
        NotSentRetry => "Not sent · Check the conversation and the input box, then try again",
        ConversationRecordMissing => "No conversation record",
        LocalHostNeeded => "Check the local host",
        OldRoomRecordMissing => "No record of the existing conversation",
        NewRoomIdMissing => "The new conversation has no ID",
        PreviousRoomRecordMissing => "No record of the previous conversation",
        TargetRoomRecordMissing => "No record of the target conversation",
        NewRoomSameHost => "A new conversation on the same host is necessary.",
        AccountOfRunUnknown => "The account of the existing run is not confirmed",
        RoomNotFound => "The conversation was not found.",
        InvalidWorkRequest => "The work request is not valid",
        SameKeyOtherInput => "The same request key has a different conversation or input.",
        OtherWorkRunning => "Other work is in progress.",
        TargetChanged => "The target of the run changed",
        OwnerConflict => "Another client also claims this run",
        PublishTitlePrivate => "Remove paths, credentials, and mentions from the public titles, then review again.",
        PublishResultUnknown => "Akra could not confirm the result of the GitHub request. Read the same plan again.",
        PublishResponseShape => "The GitHub response does not have the expected format.",
        PublishCount => "You can publish 1 to 100 tasks.",
        PublishEpicNumber => "Check the number of the existing epic.",
        PublishApprovedOnly => "Select only tasks of the approved plan.",
        PublishTaskTwice => "The same task is selected two times.",
        PublishIssueNumbers => "Check the numbers of the existing issues. You can select each issue only one time.",
        PublishPrerequisites => "Also select the prerequisite steps of the tasks to publish.",
        PublishPrerequisiteTwice => "A prerequisite task is listed two times.",
        PublishTaskIds => "Check the task IDs.",
        PublishTaskUnknown => "This task is not in the approved plan.",
        PublishStartedOther => "The target or the plan is different from the publication that already started. Check the existing issues.",
        PublishPreviewStale => "The account, the repository, the plan, or an existing issue changed. Preview again.",
        PublishRepositoryAccess => "Check the repository and your permission to manage its issues.",
        PublishAccount => "Check the GitHub account.",
        PublishRepositoryId => "Check the GitHub repository ID.",
        PublishAccountIdMissing => "The account has no ID.",
        PublishVisibility => "Check who can see the repository.",
        PublishOpenIssue => "Select an open issue in the target repository.",
        PublishOldNodeMissing => "The existing issue has no node ID.",
        PublishOldIdMissing => "The existing issue has no ID.",
        PublishOldTitle => "Check the title of the existing issue.",
        PublishAccessChanged => "The GitHub account, the repository, or the permission changed.",
        PublishIssueChanged => "An existing issue changed. The publication stopped.",
        PublishUncertain => "The result of the publication is not certain. Confirm the same goal again to look for the existing issues.",
        PublishIssueList => "Check the issue list.",
        PublishCreateUncertain => "It is not certain that the issue was created. Akra checked the latest 100 issues and does not publish more.",
        PublishOldNumber => "Check the number of the existing issue.",
        PublishNodeMissing => "The issue has no node ID.",
        PublishContentChanged => "The content, the state, or the owner of an existing GitHub issue changed. The automatic publication stopped.",
        PublishIssueId => "Check the GitHub issue ID.",
        PublishIdConflict => "Two issues have the same ID.",
        PublishLinkList => "Check the list of linked GitHub issues.",
        PublishLinkUnconfirmed => "Akra could not confirm the links of the existing issue. Check if the links changed.",
        PublishLinkUncertain => "The result of the GitHub link is not certain. Read the existing relations again.",
        BackendUnsupported => "The backend {} cannot run goals. Functions that it does not support · {}",
        OtherTurnFirstError => "Not sent, because another turn started first.",
        HostControlUnsupported => "Host control is not supported",
        NewRoomUnsupported => "New conversations are not supported",
        ChangedInOtherWindow => "The goal changed in another window. Check it again.",
        AlreadyRunning => "Work is already in progress.",
        RequestKeyFormat => "Check the format of the request key.",
        CapacityKey => "A capacity change uses hostRevision, not requestKey, to detect a repeated request.",
        PublicationUnreadable => "Could not read the publication state",
        PublishFirst => "Finish the GitHub publication, then try again.",
        KeyUsedByCommand => "Another goal command already used this request key.",
        PublishUnavailable => "Publication is not available.",
        PublishRepository => "Check the target repository.",
        ConfirmationNeeded => "An explicit confirmation is necessary.",
        OtherPublication => "Another publication is in progress.",
        GoalOrVersionChanged => "The goal or its version changed.",
        PublishStablePlan => "You can publish only an approved plan that is not changing.",
        HandoffStopped => "Automatic handover stopped · Check the existing conversation and the new one",
        TargetRechecking => "Checking again what the existing request must verify",
        ParentPending => "Complete the prerequisite goal first, then check again.",
        ParentGone => "The prerequisite goal was cancelled or does not exist · Check the project",
        BudgetSpent => "The approved number of requests or time is used · Not sent · Check the result, then resume to continue",
        RoomOrTurnChanged => "The conversation or its latest turn changed · Check the target",
        TreeChanged => "The files changed after the verification · Review the completion criteria again",
        PreviousRunNone => "There is no previous run.",
        AutoObservationWait => "Full automation · Waiting for a reading of the conversation before the continuation",
        ContinuationCheckFailed => "The check immediately before the continuation failed",
        AutoModelReplaced => "Full automation · Model replaced · {}",
        RunIdMissing => "The run has no ID",
        DeliveryRechecking => "Send result unknown · Reading the existing request again",
        ModelUnavailable => "The selected model is not available on the page · If you resume, Akra sends with the current model of the page",
        BackendCheck => "Check the approved backend. The existing request is on hold.",
        NoCurrentWork => "There is no current step.",
        ActiveRequestNone => "There is no active request.",
        SendStarted => "The start of the send is recorded",
        RequestReceived => "The work conversation received the request",
        AnswerProgress => "The answer of the same step makes progress",
        Reconnected => "Connected again · Watching the existing request again",
        RoomLimitNewRoom => "Conversation limit · A new conversation is scheduled",
        RoomLimitHandoff => "Conversation limit · Hand over to a new conversation yourself",
        StoppedBeforeSend => "Stopped before the send · No request was sent",
        ConversationStopped => "The conversation stopped · Check that the external work ended",
        StopResultUnknown => "Result of the stop unknown · Check the external run",
        WorkStoppedByUser => "You stopped this work",
        ContinuationNoProgress => "No confirmed progress after the continuation · Checking the existing request again",
        CheckConversationOrWorkEnd => "Check that the conversation or the external work ended",
        TargetOrRequestChanged => "The target of the run or the latest request changed",
        EndAnswerRecorded => "The final answer of the same request is recorded",
        CheckOriginalThenDecide => "Check the original answer and the end of the external work, then decide",
        ToolEndUnconfirmed => "No confirmed tool end · Check yourself that the external processes ended and that the criteria are met",
        NoRecentPage => "No recent page reading · Check yourself that the external processes ended and that the criteria are met",
        ContinuationUnclear => "The continuation gave an answer, but Akra could not confirm what is complete or any new evidence",
        OtherAnswerFormat => "The answer has a different format · Check the completion criteria yourself",
        ExternalEndUnconfirmed => "The end of the external run is not confirmed",
        ScreenAnswer => "The answer was read from the screen · Verify it yourself",
        PreviousEndConfirmed => "The previous run ended · Verifying the completion criteria",
        CheckResult => "Check the result",
        StartWait => "Waiting to save the state at the start of the step",
        ChangesNotComparable => "Akra cannot compare the permitted paths in this work folder · Not sent · Check the Git commit, the branch, and the merge state",
        NoChangeInPaths => "No file changed in the permitted paths.",
        ChangesOutside => "Files changed outside the permitted paths: {} · {}",
        GoalNotFound => "The goal was not found.",
        StaleWindow => "It changed in another window. Check the latest state.",
        CheckRoomAndHost => "Check the existing conversation and the host",
        AnswerQuestionYourself => "Check the original answer and the end of the external run, then answer the question yourself.",
        LinkPullFirst => "Link a PR first, then check it",
        LinkedPullVerifying => "Verifying the linked PR · Sending stopped",
        CheckNewRoomOwner => "First check which client runs the new conversation.",
        TargetRoomConnecting => "Akra is checking the connection of the target conversation.",
        NewRoomChecking => "Checking the new conversation",
        CheckHostRun => "Check the existing run on the host",
        CheckRoomEndFirst => "First check that the external run in the same conversation ended.",
        CheckQuestionAnswer => "Check the question of the current step and your answer.",
        AnswerLimit => "This goal has too many recorded answers.",
        AnsweredPullWait => "Your answer is recorded · Waiting for the evidence that the PR is complete",
        AnsweredResume => "Your answer is recorded · The current step waits to continue",
        CheckEndedRequest => "First check the external run of the request that ended.",
        OriginalEndNeeded => "The original final answer is necessary.",
        CheckRunRecords => "Check the existing run and its end record again.",
        ExternalEndNeeded => "A confirmation that the external run ended is necessary.",
        PlanApproved => "Plan approved · Waiting for its turn",
        AutoHandoffOn => "One automatic handover to a new conversation is permitted",
        AutoHandoffOff => "Automatic handover to a new conversation is off",
        AutoOn => "Full automation is on",
        AutoOff => "Full automation is off",
        AutoPlanApproved => "Full automation · Plan approved automatically",
        PausedByUser => "You paused the goal · The request in progress continues",
        ResumedByUser => "You resumed the goal",
        UserModelReplaced => "You confirmed it · Model replaced · {}",
        ModelReplacedRetry => "Model replacement confirmed · The current step waits to run again",
        ResumedRecheck => "You resumed the goal · Checking the continuation again",
        CheckThenRework => "Check the remaining conditions, then request a correction",
        PlanReviewWait => "Waiting for the plan review",
        StopRecorded => "Stop request recorded",
        VerifyFirst => "Wait for the verification to end, or correct the conditions that are not met. Then confirm.",
        FilesChangedAfterCheck => "Files changed after the verification. Check the state again.",
        CorrectionLimit => "The limit of corrections is reached",
        CorrectionRequested => "You requested a correction",
        StopRequestFirst => "First stop the request in progress.",
        CancelledByUser => "You cancelled the goal",
        NotInThisState => "You cannot do this in the current state.",
        CheckEndAndAccount => "Check that the existing run ended, and check the conversation, the account, and the host.",
        QuestionStale => "This is not the goal version and step of the current question.",
        AdviceLimit => "This goal reached the limit of coordinator AI answers.",
        AdviceApplied => "The decision of the coordinator AI is recorded · The current step waits to continue",
        ContinuationLimit => "The limit of automatic continuations is reached · Check the conditions that are not complete",
        RetryNotSentOnly => "You can request again only a step that was certainly not sent.",
        RequestNone => "There is no existing request",
        RoomAccountChanged => "The conversation, the account, the host, or the latest request changed.",
        NotSentUncertain => "It is not certain that the existing request was not sent.",
        NotSentStepRetry => "Certainly not sent · The approved current step waits to run again",
        NotSentPlanRetry => "Certainly not sent · The plan of this goal waits to be requested again",
        CoordinatorAsked => "The question was sent to the coordinator AI",
        CoordinatorStopped => "The request to the coordinator AI stopped · Your decision is needed",
        CoordinatorAnswered => "The coordinator AI answered",
        CoordinatorEscalated => "Coordinator AI · Your decision is needed",
        CoordinatorSilent => "No answer from the coordinator AI · Your decision is needed",
        HandoffNotPermitted => "Automatic handover is not permitted",
        RunEnvironmentChanged => "The environment of the existing run changed",
        RoomLimitUnconfirmed => "The conversation limit is not confirmed",
        RoomNotReusable => "The existing conversation cannot be used again",
        NewRoomCreated => "New conversation created · Waiting for the account connection",
        CheckEndAndNewRoom => "Check that the existing run ended, and check the new conversation.",
        OtherGoalRunning => "Another goal is running.",
        GoalVersionChanged => "The goal or its version changed.",
        HandoffNotPossible => "A handover is not possible in this state.",
        HandoffSaved => "Handover request saved · Waiting for the check of the target conversation",
        CheckEmptyRoom => "Check that the conversation is empty, and check the environment of the existing run.",
        PreviousRunUnknown => "The previous run is not confirmed",
        PreviousEndNotConfirmed => "Akra could not confirm that the previous run ended.",
        VerifiedScopeChanged => "The verified scope of work changed.",
        VerifiedResultChanged => "The results of completed work changed.",
        HandoffRequestNone => "There is no handover request",
        RequestEndedRoomChecking => "The existing request ended · Checking the connection of the target conversation",
        TargetAccountUnknown => "The account of the target conversation is not confirmed",
        HandedOver => "The run moved to the new conversation with the same account · Waiting for it to receive the request",
        CheckHandoffParts => "Check that the previous run ended, its results, and the account of the new conversation",
        PlanUnreadable => "Check the format of the plan or the permissions of the run.",
        BackendDisconnected => "The selected backend is not connected.",
        RequestIdOrGoal => "Check the request ID or the goal.",
        KeyUsedByGoal => "Another goal already used this request key.",
        RoomHasGoal => "This conversation already has a goal in progress.",
        ProjectInput => "Check the project information.",
        ProjectParentMissing => "The prerequisite goal was not found in the same project.",
        PlanSize => "A plan needs 1 to 32 tasks.",
        PlanIdAndTitle => "Check the step IDs and titles.",
        PlanCriteriaMissing => "Enter completion criteria for each step.",
        PlanPaths => "Check the permitted paths. Write relative paths inside the repository in one criterion, with commas between them.",
        PlanScope => "Check the scope of work and the results.",
        PlanOrder => "Prerequisites must be different IDs of earlier steps.",
        PlanDuplicateId => "A step ID is used two times.",
        PlanScopeMissing => "Enter the scope of work and the results for each step.",
        PlanEvidence => "Check the approved plan and the verification records of its prerequisites.",
        PlanRefused => "The plan cannot be approved · Requested one new version · {}",
        PlanFirstReview => "Waiting for the plan review and the first approval",
        PlanDoneRecords => "Check the records of the completed steps.",
        PlanDoneSteps => "Do not change the completed steps.",
        PlanEdited => "You edited the plan.",
        PlanReasonLength => "Enter a reason for the plan change of 1024 bytes or less.",
        PlanNewVersion => "Plan edited · Waiting for the approval of the new version",
        PullStep => "Check the step that the PR verifies",
        StepNone => "There is no current step",
        PullInput => "Check the repository, the PR, the branch, the head SHA, and the numbers of the completion criteria",
        CheckRequestAndFolder => "Check the existing request and the workspace",
        CheckHostEnd => "Check that the run on the host ended",
        AnswerHandedQuestion => "Check the request that ended, then answer the question that was given to you.",
        CheckRequestEnd => "Check that the existing request ended",
        PullLinked => "You linked the PR to the completion criteria · No more requests are sent",
        PullSourceWait => "Waiting to read GitHub",
        PullOpen => "The PR is open · Waiting for the merge result",
        PullClosed => "The PR was closed without a merge · Check the link",
        PullAccess => "Check the GitHub permission or the PR · No new request is sent",
        PullNoReview => "Merged · No independent approval of the same change is confirmed",
        PullCriteriaLeft => "Merged · Check the remaining completion criteria",
        HostEndRecheck => "The host ended · Waiting to verify the existing request again",
        HostEndUnknown => "The end of the previous run on the host is not confirmed · No more requests are sent",
        HostOccupied => "The host is in use · Akra only reads the existing run",
        ReadBudgetSpent => "The limit of reads is used · Akra reads the existing run less often",
        HostEndNoEvidence => "No evidence that the host ended · No new request is sent",
        RequestLinkChecking => "Checking the connection to the existing request · No new request is sent",
        OriginalPending => "The external work ended · The goal is on hold until the original answer is checked (check the state again or cancel)",
        HostEvidenceNeeded => "Evidence that the host ended is necessary.",
        EndAnswerUnreadable => "Akra cannot read the final answer of the existing request.",
        OriginalOfRequestNeeded => "The original final answer of the same request is necessary.",
        OriginalUnreadable => "Akra cannot read the original final answer.",
        LimitScreenOnly => "The limit of automatic continuations is reached · Akra cannot verify the end, because there is only an answer from the screen. Check the conditions that are not complete",
        WaitScreenOnly => "The automatic run waits · Akra cannot verify the end, because there is only an answer from the screen. Check the original conversation and the end of the external work",
        CheckAnswerAndRun => "Check the answer of the same request and the state of the external run.",
        EndReportUnreadable => "Akra cannot read the end report of the current step.",
        LimitReportInvalid => "The limit of automatic continuations is reached · The end report of the current step is not valid. Check the answer and the end of the external work",
        WaitReportInvalid => "The automatic run waits · The end report of the current step is not valid. Check the answer and the end of the external work",
        EndByUser => "You confirmed that the external run ended · Verify the step",
        EndByTools => "The tools recorded their end · Verify the step",
        EndByAnswer => "Full automation · The answer reports that the external run ended · Verifying the step",
        WaitExternalEnd => "The automatic run waits · The end of the external work is not confirmed · Check the Tunnel connection and the end of the work, then request a correction",
        ToolEndCheckExternal => "No confirmed tool end · Check yourself that the external run ended",
        VerifiedStepChanged => "The step to verify changed",
        RecheckEndAndTools => "Check the end of the same request and the state of the tools again",
        PullNeeded => "Link a PR · Automatic corrections stopped",
        ContinuationHeld => "The remaining conditions are not confirmed · The automatic continuation is on hold",
        ContinuationPlanned => "Some conditions are not complete · One continuation is scheduled",
        CorrectionPlanned => "One correction of the conditions that are not met is scheduled",
        EvidenceWait => "Waiting for verification data · Check the state again",
        CheckIncompleteEvidence => "Check why it is not complete, and check the existing run",
        SameFailure => "The same failure after the correction · No file changed · Find the cause, then request a correction yourself",
        CriteriaNotMet => "Some criteria are not met · Request a correction yourself",
        CheckVerification => "Check the verification result and the completion criteria yourself",
    }
}

/// 값의 자리이다. 저장한 글과 영어의 자리는 같은 순서이다.
const VALUE: &str = "{}";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GoalTextCode {
    pub code: GoalText,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub values: Vec<GoalTextValue>,
}

/// 값도 커널의 글일 수 있다. 예: 계획을 승인할 수 없는 이유.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GoalTextValue {
    pub text: String,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    pub own: Option<GoalTextCode>,
}

impl GoalText {
    /// DB 에 저장한 글이다. 고치면 이미 저장된 기록과 달라진다.
    const fn stored(self) -> &'static str {
        match self {
            Self::CapacitySettingUnverified => "호스트 설정 확인 필요",
            Self::CapacityOutOfRange => "한도는 1~1024 사이의 정수입니다",
            Self::CapacityStoreUnverified => "호스트 저장소 확인 필요",
            Self::CapacityHostChanged => "호스트 변경 · 다시 확인하세요",
            Self::CapacityLimitUnverified => "한도 설정 확인 필요",
            Self::CapacityChangedElsewhere => {
                "다른 창에서 변경됐습니다. 호스트 상태를 다시 확인하세요."
            }
            Self::CapacityOrder => "대화 ≤ ADE ≤ 호스트 순서로 한도를 지정하세요",
            Self::CapacityRequestInvalid => "호스트 제어 요청 확인 필요",
            Self::CapacityHostReplaced => "호스트 변경",
            Self::CapacityHostMissing => "호스트 확인 필요",
            Self::TurnAccountUnverifiedNotSent => "원래 목표 실행 계정 확인 실패 · 미전송",
            Self::TurnAccountUnverified => "원래 목표 실행 계정 확인 실패",
            Self::TurnAccountNotSaved => "목표 실행 계정을 저장하지 못했습니다 · 미전송",
            Self::TurnNotReady => "{} · 미전송 ({})",
            Self::TurnSendNotStarted => "전송 시작 기록 없음 · 미전송 확인",
            Self::TurnTimedOut => "관찰 시간 초과 · 기존 요청의 외부 실행 종료 미확인",
            Self::TurnNoTunnelLease => "Tunnel 실행권을 확인하지 못했습니다. Nothing was sent.",
            Self::NoToolHost => "도구 없음",
            Self::StoreUnavailable => "목표 실행 저장소를 사용할 수 없습니다.",
            Self::AccountChecked => "ChatGPT 계정 확인 완료",
            Self::LoginRequired => "ChatGPT 로그인이 필요합니다",
            Self::AccountMismatch => "원래 목표 실행 계정과 일치하지 않습니다",
            Self::AccountUnverified => "원래 목표 실행 계정을 확인할 수 없습니다",
            Self::DriverUnavailable => "ChatGPT 웹 실행기에 연결되지 않았습니다",
            Self::ManualWindow => "ChatGPT 수동 창을 닫은 뒤 다시 시도하세요",
            Self::Challenge => "ChatGPT 브라우저 확인이 필요합니다",
            Self::ConflictAccount => "원래 목표 실행 계정 확인 필요 · 자동 전송 보류",
            Self::ConflictConversation => "ChatGPT 대화방 불일치 · 자동 전송 보류",
            Self::ConflictHost => "도구 호스트 변경 또는 연결 기록 없음 · 자동 전송 보류",
            Self::ConflictTurn => "최근 요청 변경 · 자동 전송 보류",
            Self::ReportIncomplete => "최종 보고에 미충족 조건이 남아 있습니다",
            Self::StepFirst => "선행 조건 확인 · {} 먼저 진행",
            Self::StepHeld => "현재 단계 보류 · 독립 단계 먼저 진행",
            Self::DecisionNeeded => "사용자 결정 필요 · 답변 후 현재 단계 계속",
            Self::CheckExternalEnd => "외부 실행 종료 확인 필요",
            Self::SameCheckpoint => "이어가기 후 같은 체크포인트 · 진척 확인 필요",
            Self::ContinuationIncomplete => "자동 이어가기 후 미완료 · 사용자 확인 필요",
            Self::CheckRoomAndWork => "방·도구 상태 또는 남은 작업 확인 필요",
            Self::PlanWaiting => "계획 생성 대기",
            Self::GoalAdded => "목표 등록",
            Self::OtherTurnFirst => "다른 턴이 먼저 시작되어 보내지 않음 · 다시 확인",
            Self::AttemptSaved => "시도 {} · {} · 전송 의도 저장",
            Self::IndependentStepDone => "독립 단계 완료 · 보류한 단계의 결정 필요",
            Self::AllUserConfirmedFiles => {
                "Akra 미검증 파일 조건의 사용자 직접 확인 포함 · 전체 완료"
            }
            Self::StepUserConfirmedFiles => {
                "Akra 미검증 파일 조건을 사용자 직접 확인 · 다음 단계 대기"
            }
            Self::AllVerified => "전체 완료 조건 검증 완료",
            Self::StepVerified => "검증 통과 · 다음 단계 대기",
            Self::DriverRecordMissing => "드라이버 요청 기록 누락 · 전송 결과 불명",
            Self::DeliveryUnknown => "전송 결과 불명 · 기존 요청 확인 필요",
            Self::StopUnconfirmed => "중지 확인 응답 없음 · 외부 실행 확인 필요",
            Self::StoppedByUser => "사용자가 중지한 요청",
            Self::RateLimited => "사용량 제한 · 재시도 시각 대기",
            Self::PreviousEndUnknown => "이전 실행 종료 미확인 · 자동 전송 보류",
            Self::ToolApprovalWait => "도구 승인 대기",
            Self::OldPageAnswer => "이전 페이지 응답 도착 · 최신 상태 재확인",
            Self::EndRecorded => "종료 기록 확인 · 결과 검증 대기",
            Self::TunnelLost => "이 PC Tunnel 연결 끊김 · 기존 요청 확인 중",
            Self::PageLost => "페이지 연결 끊김 · 기존 요청 확인 중",
            Self::RecheckAccountPage => "원래 계정과 페이지 재확인 대기",
            Self::DeliveryWait => "전송 확인 대기 · 기존 요청 확인 중",
            Self::PageObservationWait => "새 페이지 관측 대기 · 동일 요청 재확인 중",
            Self::ToolsActive => "도구 작업 상태 확인 중",
            Self::UserActionWait => "사용자 조치 대기",
            Self::Stalled => "진척 정체 의심 · 동일 요청 재확인 중",
            Self::Observing => "응답 관찰 중",
            Self::ObservingWithoutTools => "응답 관찰 중 · 도구 기록 확인 불가",
            Self::NotSentDraft => {
                "미전송 확인 · ChatGPT 입력창에 초안이 남아 있습니다. 확인 후 재시도하세요"
            }
            Self::NotSentRetry => "미전송 확인 · 기존 대화와 입력창 확인 후 재시도",
            Self::ConversationRecordMissing => "대화 기록 없음",
            Self::LocalHostNeeded => "로컬 호스트 확인 필요",
            Self::OldRoomRecordMissing => "기존 방 기록 없음",
            Self::NewRoomIdMissing => "새 방 식별자 없음",
            Self::PreviousRoomRecordMissing => "이전 방 기록 없음",
            Self::TargetRoomRecordMissing => "대상 방 기록 없음",
            Self::NewRoomSameHost => "동일 호스트의 새 대화가 필요합니다.",
            Self::AccountOfRunUnknown => "기존 실행 계정 미확인",
            Self::RoomNotFound => "대화방을 찾을 수 없습니다.",
            Self::InvalidWorkRequest => "유효하지 않은 작업 요청",
            Self::SameKeyOtherInput => "같은 요청 키의 방이나 입력이 다릅니다.",
            Self::OtherWorkRunning => "다른 작업이 진행 중입니다.",
            Self::TargetChanged => "실행 대상 변경",
            Self::OwnerConflict => "실행권 충돌",
            Self::PublishTitlePrivate => {
                "공개할 제목에서 경로·인증 정보·멘션을 제거한 뒤 다시 검토하세요."
            }
            Self::PublishResultUnknown => {
                "GitHub 요청 결과를 확인하지 못했습니다. 같은 계획을 다시 조회하세요."
            }
            Self::PublishResponseShape => "GitHub 응답 형식을 확인하세요.",
            Self::PublishCount => "발행 가능한 작업은 1~100개입니다.",
            Self::PublishEpicNumber => "기존 Epic 번호를 확인하세요.",
            Self::PublishApprovedOnly => "승인한 계획의 작업만 선택하세요.",
            Self::PublishTaskTwice => "같은 작업을 중복 선택했습니다.",
            Self::PublishIssueNumbers => {
                "기존 이슈 번호를 확인하세요. 각 이슈를 한 번만 선택할 수 있습니다."
            }
            Self::PublishPrerequisites => "발행할 작업의 선행 단계도 선택하세요.",
            Self::PublishPrerequisiteTwice => "선행 작업이 중복됩니다.",
            Self::PublishTaskIds => "작업 ID를 확인하세요.",
            Self::PublishTaskUnknown => "승인한 계획에 없는 작업입니다.",
            Self::PublishStartedOther => {
                "이미 게시를 시작한 대상이나 계획이 달라졌습니다. 기존 이슈를 확인하세요."
            }
            Self::PublishPreviewStale => {
                "계정·저장소·계획 또는 기존 이슈가 달라졌습니다. 다시 미리보세요."
            }
            Self::PublishRepositoryAccess => "저장소와 이슈 관리 권한을 확인하세요.",
            Self::PublishAccount => "GitHub 계정을 확인하세요.",
            Self::PublishRepositoryId => "GitHub 저장소 ID를 확인하세요.",
            Self::PublishAccountIdMissing => "계정 ID가 없습니다.",
            Self::PublishVisibility => "저장소 공개 범위를 확인하세요.",
            Self::PublishOpenIssue => "대상 저장소에서 열려 있는 이슈를 선택하세요.",
            Self::PublishOldNodeMissing => "기존 이슈 식별자가 없습니다.",
            Self::PublishOldIdMissing => "기존 이슈 ID가 없습니다.",
            Self::PublishOldTitle => "기존 이슈 제목을 확인하세요.",
            Self::PublishAccessChanged => "GitHub 계정·저장소 또는 권한이 변경되었습니다.",
            Self::PublishIssueChanged => "기존 이슈가 변경되었습니다. 게시를 멈췄습니다.",
            Self::PublishUncertain => {
                "게시 응답이 불확실합니다. 같은 목표를 다시 확인하면 기존 이슈를 조회합니다."
            }
            Self::PublishIssueList => "이슈 목록을 확인하세요.",
            Self::PublishCreateUncertain => {
                "이슈 생성 결과가 불확실합니다. 최근 100건을 확인했으며 추가 게시를 보류합니다."
            }
            Self::PublishOldNumber => "기존 이슈의 번호를 확인하세요.",
            Self::PublishNodeMissing => "이슈 식별자가 없습니다.",
            Self::PublishContentChanged => {
                "기존 GitHub 이슈의 내용·상태·소유자가 변경되었습니다. 자동 게시를 멈췄습니다."
            }
            Self::PublishIssueId => "GitHub 이슈 ID를 확인하세요.",
            Self::PublishIdConflict => "이슈 식별자 충돌입니다.",
            Self::PublishLinkList => "GitHub 이슈 연결 목록을 확인하세요.",
            Self::PublishLinkUnconfirmed => {
                "기존 이슈 연결을 확인하지 못했습니다. 연결 변경 여부를 검토하세요."
            }
            Self::PublishLinkUncertain => {
                "GitHub 연결 결과가 불확실합니다. 기존 관계를 다시 조회하세요."
            }
            Self::BackendUnsupported => {
                "{} 백엔드에서 목표를 실행할 수 없습니다. 지원하지 않는 기능 · {}"
            }
            Self::OtherTurnFirstError => "다른 턴이 먼저 시작되어 보내지 않았습니다.",
            Self::HostControlUnsupported => "호스트 제어 미지원",
            Self::NewRoomUnsupported => "새 방 생성 미지원",
            Self::ChangedInOtherWindow => "다른 창에서 목표가 변경됐습니다. 다시 확인하세요.",
            Self::AlreadyRunning => "이미 실행 중인 작업이 있습니다.",
            Self::RequestKeyFormat => "요청 키 형식을 확인하세요.",
            Self::CapacityKey => {
                "capacity 변경은 requestKey 대신 hostRevision으로 재전송을 검사합니다."
            }
            Self::PublicationUnreadable => "게시 상태 확인 실패",
            Self::PublishFirst => "GitHub 게시를 마친 뒤 다시 시도하세요.",
            Self::KeyUsedByCommand => "다른 목표 명령이 이 요청 키를 이미 사용했습니다.",
            Self::PublishUnavailable => "게시 기능을 사용할 수 없습니다.",
            Self::PublishRepository => "대상 저장소를 확인하세요.",
            Self::ConfirmationNeeded => "명시적 확인이 필요합니다.",
            Self::OtherPublication => "다른 게시가 진행 중입니다.",
            Self::GoalOrVersionChanged => "목표 또는 버전이 변경됐습니다.",
            Self::PublishStablePlan => "안정된 승인 계획만 게시할 수 있습니다.",
            Self::HandoffStopped => "자동 인계 중단 · 기존 대화와 새 방을 확인하세요",
            Self::TargetRechecking => "기존 요청의 검증 대상을 다시 확인하는 중",
            Self::ParentPending => "선행 목표를 먼저 완료한 뒤 다시 확인하세요.",
            Self::ParentGone => "선행 목표가 취소되었거나 없습니다 · 프로젝트 확인 필요",
            Self::BudgetSpent => {
                "승인한 요청 횟수 또는 시간 소진 · 보내지 않음 · 결과를 확인하고 계속하려면 재개하세요"
            }
            Self::RoomOrTurnChanged => "방 또는 최근 턴 변경 · 대상 확인 필요",
            Self::TreeChanged => "검증 뒤 작업 트리 변경 · 완료 기준 재검토 필요",
            Self::PreviousRunNone => "이전 실행이 없습니다.",
            Self::AutoObservationWait => "완전 자동화 · 이어가기 전 대화 관측 대기",
            Self::ContinuationCheckFailed => "이어가기 직전 재확인 실패",
            Self::AutoModelReplaced => "완전 자동화 · 모델 대체 · {}",
            Self::RunIdMissing => "실행 식별자 없음",
            Self::DeliveryRechecking => "전송 결과 불명 · 기존 요청 재조회",
            Self::ModelUnavailable => {
                "선택한 모델을 페이지에서 고를 수 없음 · 재개하면 페이지 현재 모델로 보냅니다"
            }
            Self::BackendCheck => "승인한 실행 백엔드를 확인하세요. 기존 요청을 보류합니다.",
            Self::NoCurrentWork => "현재 작업이 없습니다.",
            Self::ActiveRequestNone => "활성 요청이 없습니다.",
            Self::SendStarted => "전송 시작 기록 확인",
            Self::RequestReceived => "같은 작업 대화에서 요청 수신 확인",
            Self::AnswerProgress => "같은 작업의 응답 진척 관측",
            Self::Reconnected => "연결 복구 · 기존 요청 관측 재개",
            Self::RoomLimitNewRoom => "대화 한도 · 새 대화 생성 예약",
            Self::RoomLimitHandoff => "대화 한도 · 직접 인계 필요",
            Self::StoppedBeforeSend => "전송 전에 중지 · 보낸 요청 없음",
            Self::ConversationStopped => "대화 중지 확인 · 외부 작업 종료를 확인하세요",
            Self::StopResultUnknown => "중지 결과 불명 · 외부 실행 확인 필요",
            Self::WorkStoppedByUser => "직접 중지한 작업",
            Self::ContinuationNoProgress => "이어가기 후 실질 진척 미확인 · 기존 요청 재확인 중",
            Self::CheckConversationOrWorkEnd => "대화 또는 외부 작업 종료 확인 필요",
            Self::TargetOrRequestChanged => "실행 대상 또는 최근 요청 변경",
            Self::EndAnswerRecorded => "같은 요청의 종료 응답 기록 확인",
            Self::CheckOriginalThenDecide => "원본 응답과 외부 작업 종료 확인 뒤 사용자 판단 필요",
            Self::ToolEndUnconfirmed => {
                "도구 종료 기록 미확인 · 외부 프로세스 종료와 완료 조건을 직접 확인하세요"
            }
            Self::NoRecentPage => {
                "최신 페이지 관측 없음 · 외부 프로세스 종료와 완료 조건을 직접 확인하세요"
            }
            Self::ContinuationUnclear => {
                "이어가기 응답은 왔지만 완료 범위나 새 근거를 확인하지 못했습니다"
            }
            Self::OtherAnswerFormat => "형식이 다른 응답 · 완료 조건을 직접 확인하세요",
            Self::ExternalEndUnconfirmed => "외부 실행 종료 미확인",
            Self::ScreenAnswer => "화면 대체 응답 · 직접 검증 필요",
            Self::PreviousEndConfirmed => "이전 실행 종료 확인 · 완료 조건 검증",
            Self::CheckResult => "결과 확인 필요",
            Self::StartWait => "단계 시작 상태 저장 대기",
            Self::ChangesNotComparable => {
                "허용 경로를 비교할 수 없는 작업 폴더 · 보내지 않음 · Git 커밋, 브랜치와 병합 상태를 확인하세요"
            }
            Self::NoChangeInPaths => "허용 경로에서 바뀐 파일이 없습니다.",
            Self::ChangesOutside => "허용 경로 밖에서 바뀐 파일 {}개 · {}",
            Self::GoalNotFound => "목표를 찾을 수 없습니다.",
            Self::StaleWindow => "다른 창에서 변경됐습니다. 최신 상태를 확인하세요.",
            Self::CheckRoomAndHost => "기존 방과 호스트를 확인하세요",
            Self::AnswerQuestionYourself => {
                "원본 응답과 외부 실행 종료 확인 뒤 질문에 직접 답하세요."
            }
            Self::LinkPullFirst => "먼저 PR을 연결해 확인하세요",
            Self::LinkedPullVerifying => "연결된 PR 검증 중 · 전송 중단",
            Self::CheckNewRoomOwner => "새 대화의 실행권을 먼저 확인하세요.",
            Self::TargetRoomConnecting => "대상 대화의 연결 확인이 진행 중입니다.",
            Self::NewRoomChecking => "새 대화 생성 확인 중",
            Self::CheckHostRun => "기존 호스트 실행 확인 필요",
            Self::CheckRoomEndFirst => "동일한 방에서 외부 실행이 종료됐음을 먼저 확인하세요.",
            Self::CheckQuestionAnswer => "현재 단계의 질문과 답변을 확인하세요.",
            Self::AnswerLimit => "이 목표의 답변 기록 한도를 초과했습니다.",
            Self::AnsweredPullWait => "사용자 답변 반영 · PR 완료 증거 확인 대기",
            Self::AnsweredResume => "사용자 답변 반영 · 현재 단계 재개 대기",
            Self::CheckEndedRequest => "종료된 요청의 외부 실행을 먼저 확인하세요.",
            Self::OriginalEndNeeded => "원본 종료 응답이 필요합니다.",
            Self::CheckRunRecords => "기존 실행과 종료 기록을 다시 확인하세요.",
            Self::ExternalEndNeeded => "외부 실행 종료 확인이 필요합니다.",
            Self::PlanApproved => "계획 승인 · 실행 순서 대기",
            Self::AutoHandoffOn => "새 대화 자동 인계 1회 허용",
            Self::AutoHandoffOff => "새 대화 자동 인계 해제",
            Self::AutoOn => "완전 자동화 켬",
            Self::AutoOff => "완전 자동화 끔",
            Self::AutoPlanApproved => "완전 자동화 · 계획 자동 승인",
            Self::PausedByUser => "사용자 일시정지 · 진행 중 요청은 유지",
            Self::ResumedByUser => "사용자 재개",
            Self::UserModelReplaced => "사용자 확인 · 모델 대체 · {}",
            Self::ModelReplacedRetry => "모델 대체 확인 · 현재 단계 재시도 대기",
            Self::ResumedRecheck => "사용자 재개 · 이어가기 재확인",
            Self::CheckThenRework => "남은 조건을 확인한 뒤 보완을 요청하세요",
            Self::PlanReviewWait => "계획 검토 대기",
            Self::StopRecorded => "중지 요청 기록",
            Self::VerifyFirst => "검증이 끝나거나 미충족 조건을 보완한 뒤 확인하세요.",
            Self::FilesChangedAfterCheck => {
                "검증 뒤에 파일이 바뀌었습니다. 상태를 다시 확인하세요."
            }
            Self::CorrectionLimit => "보완 횟수 초과",
            Self::CorrectionRequested => "사용자 보완 요청",
            Self::StopRequestFirst => "진행 중인 요청을 먼저 중지하세요.",
            Self::CancelledByUser => "사용자 취소",
            Self::NotInThisState => "현재 상태에서는 이 작업을 수행할 수 없습니다.",
            Self::CheckEndAndAccount => "기존 실행 종료와 대화, 계정, 호스트를 확인하세요.",
            Self::QuestionStale => "현재 질문의 목표 버전과 단계가 아닙니다.",
            Self::AdviceLimit => "이 목표의 조정 AI 답변 한도를 초과했습니다.",
            Self::AdviceApplied => "조정 AI 판단 반영 · 현재 단계 재개 대기",
            Self::ContinuationLimit => "자동 이어가기 한도 도달 · 미완료 조건을 확인하세요",
            Self::RetryNotSentOnly => "확정 미전송 단계만 다시 요청할 수 있습니다.",
            Self::RequestNone => "기존 요청 없음",
            Self::RoomAccountChanged => "기존 대화·계정·호스트 또는 최근 요청이 변경됐습니다.",
            Self::NotSentUncertain => "기존 요청의 미전송을 확정할 수 없습니다.",
            Self::NotSentStepRetry => "확정 미전송 · 승인된 현재 단계 재시도 대기",
            Self::NotSentPlanRetry => "확정 미전송 · 기존 목표의 계획 재요청 대기",
            Self::CoordinatorAsked => "조정 AI에 질문 전달",
            Self::CoordinatorStopped => "조정 AI 요청 중지 · 사용자 결정 필요",
            Self::CoordinatorAnswered => "조정 AI 답변 확인",
            Self::CoordinatorEscalated => "조정 AI · 사용자 결정 필요",
            Self::CoordinatorSilent => "조정 AI 답변 없음 · 사용자 결정 필요",
            Self::HandoffNotPermitted => "자동 인계 권한 없음",
            Self::RunEnvironmentChanged => "기존 실행 환경 변경",
            Self::RoomLimitUnconfirmed => "대화 한도 미확인",
            Self::RoomNotReusable => "기존 대화 재사용 불가",
            Self::NewRoomCreated => "새 대화 생성 확인 · 계정 연결 대기",
            Self::CheckEndAndNewRoom => "기존 실행 종료와 새 대화를 확인하세요.",
            Self::OtherGoalRunning => "다른 목표가 실행 중입니다.",
            Self::GoalVersionChanged => "목표나 버전이 변경됐습니다.",
            Self::HandoffNotPossible => "인계할 수 없는 상태입니다.",
            Self::HandoffSaved => "인계 요청 저장 · 대상 방 확인 대기",
            Self::CheckEmptyRoom => "빈 방과 기존 실행 환경을 확인하세요.",
            Self::PreviousRunUnknown => "이전 실행 미확인",
            Self::PreviousEndNotConfirmed => "이전 실행의 종료를 확인하지 못했습니다.",
            Self::VerifiedScopeChanged => "검증한 작업 범위가 바뀌었습니다.",
            Self::VerifiedResultChanged => "완료한 작업의 산출물이 변경됐습니다.",
            Self::HandoffRequestNone => "인계 요청 없음",
            Self::RequestEndedRoomChecking => "기존 요청 종료 확인 · 대상 방 연결 확인 중",
            Self::TargetAccountUnknown => "대상 방의 실행 계정 미확인",
            Self::HandedOver => "같은 계정으로 실행권 이전 · 요청 수신 대기",
            Self::CheckHandoffParts => "이전 실행 종료와 산출물, 새 방의 계정 연결을 확인하세요",
            Self::PlanUnreadable => "계획 형식 또는 실행 권한을 확인하세요.",
            Self::BackendDisconnected => "선택한 실행 백엔드에 연결되어 있지 않습니다.",
            Self::RequestIdOrGoal => "요청 ID 또는 목표를 확인하세요.",
            Self::KeyUsedByGoal => "다른 목표가 이 요청 키를 이미 사용했습니다.",
            Self::RoomHasGoal => "이 방에는 이미 진행 중인 목표가 있습니다.",
            Self::ProjectInput => "프로젝트 정보를 확인하세요.",
            Self::ProjectParentMissing => "같은 프로젝트의 선행 목표를 찾을 수 없습니다.",
            Self::PlanSize => "계획에는 1~32개 작업이 필요합니다.",
            Self::PlanIdAndTitle => "단계 ID와 제목을 확인하세요.",
            Self::PlanCriteriaMissing => "단계마다 완료 기준을 입력하세요.",
            Self::PlanPaths => {
                "허용 경로를 확인하세요. 저장소 안의 상대 경로를 쉼표로 나눠 기준 하나에 쓰세요."
            }
            Self::PlanScope => "작업 범위와 산출물을 확인하세요.",
            Self::PlanOrder => "선행 작업은 앞에 있는 서로 다른 ID여야 합니다.",
            Self::PlanDuplicateId => "중복된 단계 ID입니다.",
            Self::PlanScopeMissing => "단계마다 작업 범위와 산출물을 입력하세요.",
            Self::PlanEvidence => "승인한 계획과 선행 작업의 검증 기록을 확인하세요.",
            Self::PlanRefused => "계획을 승인할 수 없음 · 다시 작성 1회 요청 · {}",
            Self::PlanFirstReview => "계획 검토와 최초 승인 대기",
            Self::PlanDoneRecords => "완료한 단계 기록을 확인하세요.",
            Self::PlanDoneSteps => "완료한 단계는 그대로 유지하세요.",
            Self::PlanEdited => "사용자가 작업 계획을 수정했습니다.",
            Self::PlanReasonLength => "계획 변경 이유는 1024바이트 이내로 입력하세요.",
            Self::PlanNewVersion => "계획 수정 · 새 버전 승인 대기",
            Self::PullStep => "PR 검증 대상 단계를 확인하세요",
            Self::StepNone => "현재 단계 없음",
            Self::PullInput => "저장소·PR·브랜치·head SHA와 완료 조건 번호를 확인하세요",
            Self::CheckRequestAndFolder => "기존 요청과 작업공간 확인 필요",
            Self::CheckHostEnd => "호스트 실행 종료 확인 필요",
            Self::AnswerHandedQuestion => {
                "종료된 요청을 확인한 뒤 사람에게 전달된 질문에 답하세요."
            }
            Self::CheckRequestEnd => "기존 요청 종료 확인 필요",
            Self::PullLinked => "사용자가 PR과 완료 조건 연결 · 추가 전송 중단",
            Self::PullSourceWait => "GitHub 원본 확인 대기",
            Self::PullOpen => "PR 열림 · 머지 결과 확인 대기",
            Self::PullClosed => "머지 없이 닫힌 PR · 연결 확인 필요",
            Self::PullAccess => "GitHub 권한 또는 PR 대상 확인 필요 · 재전송 보류",
            Self::PullNoReview => "머지 확인 · 같은 변경의 독립 승인 미확인",
            Self::PullCriteriaLeft => "머지 확인 · 남은 완료 조건 확인 필요",
            Self::HostEndRecheck => "호스트 종료 확인 · 기존 요청 재검증 대기",
            Self::HostEndUnknown => "이전 호스트 실행 종료 미확인 · 추가 전송 보류",
            Self::HostOccupied => "호스트 점유 중 · 기존 실행만 조회",
            Self::ReadBudgetSpent => "조회 예산 소진 · 기존 실행만 드물게 조회",
            Self::HostEndNoEvidence => "호스트 종료 증거 없음 · 재전송 보류",
            Self::RequestLinkChecking => "기존 요청 연결 확인 중 · 재전송 보류",
            Self::OriginalPending => {
                "외부 작업 종료 · 원본 응답 확인 전 목표 보류 (상태 재확인 또는 취소)"
            }
            Self::HostEvidenceNeeded => "호스트 종료 증거가 필요합니다.",
            Self::EndAnswerUnreadable => "기존 요청의 종료 응답을 확인할 수 없습니다.",
            Self::OriginalOfRequestNeeded => "같은 요청의 원본 종료 응답이 필요합니다.",
            Self::OriginalUnreadable => "원본 종료 응답을 확인할 수 없습니다.",
            Self::LimitScreenOnly => {
                "자동 이어가기 한도 도달 · 화면 응답만 있어 종료를 검증할 수 없습니다. 미완료 조건을 확인하세요"
            }
            Self::WaitScreenOnly => {
                "자동 실행 대기 · 화면 응답만 있어 종료를 검증할 수 없습니다. 원본 대화와 외부 작업 종료를 확인하세요"
            }
            Self::CheckAnswerAndRun => "같은 요청의 응답과 외부 실행 상태를 확인하세요.",
            Self::EndReportUnreadable => "현재 단계의 종료 보고를 확인할 수 없습니다.",
            Self::LimitReportInvalid => {
                "자동 이어가기 한도 도달 · 현재 단계의 종료 보고가 유효하지 않습니다. 응답과 외부 작업 종료를 확인하세요"
            }
            Self::WaitReportInvalid => {
                "자동 실행 대기 · 현재 단계의 종료 보고가 유효하지 않습니다. 응답과 외부 작업 종료를 확인하세요"
            }
            Self::EndByUser => "사용자가 외부 실행 종료를 확인함 · 단계 검증 필요",
            Self::EndByTools => "도구 종료 기록 확인 · 단계 검증 필요",
            Self::EndByAnswer => "완전 자동화 · 응답의 외부 실행 종료 보고로 확인 · 단계 검증",
            Self::WaitExternalEnd => {
                "자동 실행 대기 · 외부 작업 종료 미확인 · Tunnel 연결과 작업 종료를 확인한 뒤 보완 요청을 누르세요"
            }
            Self::ToolEndCheckExternal => {
                "도구 종료 기록 미확인 · 외부 실행 종료를 직접 확인하세요"
            }
            Self::VerifiedStepChanged => "검증 대상 단계 변경",
            Self::RecheckEndAndTools => "동일 요청의 종료와 도구 상태 재확인 필요",
            Self::PullNeeded => "PR 연결 필요 · 자동 보완 중단",
            Self::ContinuationHeld => "남은 조건 미확인 · 자동 이어가기 보류",
            Self::ContinuationPlanned => "미완료 조건 확인 · 이어가기 1회 예약",
            Self::CorrectionPlanned => "미충족 조건 1회 보완 예약",
            Self::EvidenceWait => "검증 자료 대기 · 상태 재확인 필요",
            Self::CheckIncompleteEvidence => "미완료 근거와 기존 실행 확인 필요",
            Self::SameFailure => {
                "보완 뒤에도 같은 실패 · 바뀐 파일 없음 · 원인을 확인하고 직접 보완 요청 필요"
            }
            Self::CriteriaNotMet => "미충족 기준 확인 · 직접 보완 요청 필요",
            Self::CheckVerification => "검증 결과와 완료 기준을 직접 확인하세요",
        }
    }

    /// 보낼 글과 그 code 이다. 표에 없는 글은 그대로이고 code 가 없다.
    pub fn sent(stored: &str) -> (String, Option<GoalTextCode>) {
        let Some((code, values)) = Self::find(stored) else {
            return (stored.to_owned(), None);
        };
        let values: Vec<_> = values
            .into_iter()
            .map(|value| {
                // 다른 값은 모델 이름, 단계 ID, 파일이다. 커널의 글과 같아도 옮기지 않는다.
                let (text, own) = match code {
                    Self::PlanRefused | Self::TurnNotReady => Self::sent(value),
                    _ => (value.to_owned(), None),
                };
                GoalTextValue { text, own }
            })
            .collect();
        let text = filled(
            code.english(),
            values.iter().map(|value| value.text.as_str()),
        );
        (text, Some(GoalTextCode { code, values }))
    }

    fn find(stored: &str) -> Option<(Self, Vec<&str>)> {
        static EXACT: LazyLock<HashMap<&str, GoalText>> = LazyLock::new(|| {
            let stored = GoalText::ALL.iter().map(|text| (text.stored(), *text));
            stored.filter(|(text, _)| !text.contains(VALUE)).collect()
        });
        static WITH_VALUES: LazyLock<Vec<GoalText>> = LazyLock::new(|| {
            let has_values = |text: &GoalText| text.stored().contains(VALUE);
            GoalText::ALL.iter().copied().filter(has_values).collect()
        });
        if let Some(text) = EXACT.get(stored) {
            return Some((*text, Vec::new()));
        }
        WITH_VALUES
            .iter()
            .find_map(|text| Some((*text, values_in(text.stored(), stored)?)))
    }
}

/// `template` 의 자리마다 들어간 값이다. 글이 맞지 않으면 None 이다.
fn values_in<'a>(template: &str, text: &'a str) -> Option<Vec<&'a str>> {
    let mut parts = template.split(VALUE).peekable();
    let mut rest = text.strip_prefix(parts.next()?)?;
    let mut values = Vec::new();
    while let Some(part) = parts.next() {
        let (value, after) = if parts.peek().is_none() {
            (rest.strip_suffix(part)?, "")
        } else {
            rest.split_once(part)?
        };
        values.push(value);
        rest = after;
    }
    Some(values)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stored_text_gives_back_its_code_and_english() {
        for text in GoalText::ALL {
            let stored = text.stored();
            assert_eq!(
                stored.matches(VALUE).count(),
                text.english().matches(VALUE).count()
            );
            let (sent, own) = GoalText::sent(&stored.replace(VALUE, "x"));
            assert_eq!(own.unwrap().code, *text);
            assert_eq!(sent, text.english().replace(VALUE, "x"));
        }
        let written = "사람이 쓴 까닭";
        assert_eq!(GoalText::sent(written), (written.to_owned(), None));
    }

    #[test]
    fn the_values_of_a_stored_text_are_kept() {
        let (sent, own) = GoalText::sent("시도 3 · chatgpt-poc · 모델 · 전송 의도 저장");
        assert_eq!(
            sent,
            "Attempt 3 · chatgpt-poc · 모델 · Intent to send saved"
        );
        let values = own.unwrap().values;
        assert_eq!(values[1].text, "chatgpt-poc · 모델");

        let refused = "계획을 승인할 수 없음 · 다시 작성 1회 요청 · 중복된 단계 ID입니다.";
        let (sent, own) = GoalText::sent(refused);
        assert!(sent.ends_with("Requested one new version · A step ID is used two times."));
        assert_eq!(
            serde_json::to_value(own).unwrap(),
            serde_json::json!({"code": "plan_refused", "values": [
                {"text": "A step ID is used two times.", "code": "plan_duplicate_id"}
            ]})
        );
        let step = GoalText::sent("선행 조건 확인 · 사용자 취소 먼저 진행")
            .1
            .unwrap();
        assert_eq!(step.values[0].text, "사용자 취소");
        assert_eq!(step.values[0].own, None);
    }
}
