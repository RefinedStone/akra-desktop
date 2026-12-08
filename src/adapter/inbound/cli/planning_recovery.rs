use std::ffi::{OsStr, OsString};
use std::io::Write;

use anyhow::{Result, bail};

use crate::application::port::inbound::planning_recovery_port::{
    PlanningLegacyImportResponse, PlanningRecoveryResponse,
};

pub(super) const USAGE: &str = "Usage: akra planning-recovery diagnose [workspace_dir]
       akra planning-recovery import --source <legacy_path> [workspace_dir]";

pub(crate) fn is_command(command: &OsStr) -> bool {
    command == OsStr::new("planning-recovery")
}

pub(super) fn run(args: &[OsString], stdout: &mut impl Write) -> Result<i32> {
    let (action, workspace) = match args {
        [action, flag, source] if action == "import" && flag == "--source" => {
            return run_import(source, None, stdout);
        }
        [action, flag, source, workspace] if action == "import" && flag == "--source" => {
            return run_import(source, Some(workspace), stdout);
        }
        [action] => (action, None),
        [action, workspace] => (action, Some(workspace.as_os_str())),
        _ => bail!("{USAGE}"),
    };
    if action != OsStr::new("diagnose") {
        bail!("{USAGE}");
    }
    let workspace = super::resolve_workspace_path(workspace)?;
    super::validate_workspace_path(&workspace).map_err(anyhow::Error::msg)?;
    let recovery = crate::composition::production::build_planning_recovery_port();
    match recovery.diagnose(&workspace)? {
        PlanningRecoveryResponse::Absent => {
            writeln!(stdout, "legacy_namespace: absent")?;
            writeln!(
                stdout,
                "현재 프로필에서 구형 저장 경로를 찾지 못했습니다. 이전에 사용한 AKRA_HOME을 확인하세요."
            )?;
        }
        PlanningRecoveryResponse::Occupied(path) => {
            writeln!(stdout, "legacy_namespace: occupied")?;
            writeln!(stdout, "path: {}", path.display())?;
            writeln!(
                stdout,
                "구형 저장 경로가 이미 사용 중입니다. 같은 경로에 새 Git 저장소를 만들 수 있으므로 경로만으로는 현재 저장소 소유임을 증명할 수 없습니다."
            )?;
            writeln!(
                stdout,
                "기존 데이터를 그대로 보관하세요. DB를 열거나 선택하지 않았고, 복사·가져오기·변경도 하지 않았습니다."
            )?;
            writeln!(
                stdout,
                "이 데이터가 현재 저장소의 것이면 Akra를 모두 종료하고 `akra planning-recovery import --source \"{}\"`로 복사해 가져오세요. 원본은 바뀌지 않습니다.",
                path.display()
            )?;
        }
        PlanningRecoveryResponse::SameAsCurrentNamespace(path) => {
            writeln!(stdout, "legacy_namespace: overlaps_current_namespace")?;
            writeln!(stdout, "path: {}", path.display())?;
            writeln!(
                stdout,
                "구형 저장 경로가 현재 저장소의 경로 표식과 겹칩니다. 경로만으로는 DB의 소유를 증명할 수 없습니다."
            )?;
            writeln!(
                stdout,
                "기존 데이터를 그대로 보관하세요. DB를 열거나 변경하지 않았습니다."
            )?;
        }
    }
    Ok(0)
}

fn run_import(
    source: &OsString,
    workspace: Option<&OsString>,
    stdout: &mut impl Write,
) -> Result<i32> {
    let workspace = super::resolve_workspace_path(workspace.map(OsString::as_os_str))?;
    super::validate_workspace_path(&workspace).map_err(anyhow::Error::msg)?;
    let source = super::resolve_workspace_path(Some(source.as_os_str()))?;
    match crate::composition::production::import_legacy_planning_authority(&workspace, &source)? {
        PlanningLegacyImportResponse::Imported {
            destination,
            task_count,
            set_aside,
        } => {
            writeln!(stdout, "legacy_import: imported")?;
            writeln!(stdout, "destination: {}", destination.display())?;
            writeln!(stdout, "tasks: {task_count}")?;
            if let Some(set_aside) = set_aside {
                writeln!(stdout, "set_aside: {}", set_aside.display())?;
                writeln!(
                    stdout,
                    "작업이 없던 기존 DB는 지우지 않고 위 경로로 옮겼습니다."
                )?;
            }
            writeln!(
                stdout,
                "구형 DB는 바뀌지 않았습니다. 구형 버전은 계속 그 DB를 씁니다. 새 버전의 변경은 구형 DB에 반영되지 않습니다."
            )?;
        }
        PlanningLegacyImportResponse::AlreadyImported { destination } => {
            writeln!(stdout, "legacy_import: already_imported")?;
            writeln!(stdout, "destination: {}", destination.display())?;
            writeln!(stdout, "이미 가져왔습니다. 아무것도 바꾸지 않았습니다.")?;
        }
    }
    Ok(0)
}
