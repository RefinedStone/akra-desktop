import type { VaultRestoreBridge } from "../../shared/bridge";
import { t } from "../../shared/i18n";

function labelled(text: string, input: HTMLInputElement): HTMLLabelElement {
  const label = document.createElement("label");
  const name = document.createElement("span");
  name.textContent = text;
  label.append(name, input);
  return label;
}

/** This form exists only in the private vault window. Never persist a selection, key or result. */
export function archivePreview(bridge: VaultRestoreBridge, generation: number): HTMLElement {
  const section = document.createElement("section");
  section.setAttribute("aria-label", t("vaultRestore.backupCheck"));
  const file = document.createElement("input"); file.type = "file"; file.setAttribute("aria-label", t("vaultRestore.backupFileInput"));
  const key = document.createElement("input"); key.type = "password"; key.autocomplete = "off"; key.maxLength = 128; key.spellcheck = false; key.setAttribute("aria-label", t("vaultRestore.backupKeyInput"));
  const verify = document.createElement("button"); verify.type = "button"; verify.textContent = t("vaultRestore.checkBackup");
  const cancel = document.createElement("button"); cancel.type = "button"; cancel.textContent = t("vaultRestore.cancelCheck");
  const report = document.createElement("p"); report.setAttribute("role", "status");
  const projects = document.createElement("select"); projects.setAttribute("aria-label", t("vaultRestore.sourceProjects")); projects.hidden = true;
  const note = document.createElement("p"); note.textContent = t("vaultRestore.backupHint");
  const save = document.createElement("button"); save.type = "button"; save.textContent = t("vaultRestore.exportBackup");
  const exported = document.createElement("p"); exported.setAttribute("role", "status");
  save.onclick = async () => {
    save.disabled = true;
    exported.textContent = "";
    try {
      const response = await bridge.exportBackup(generation);
      if (!section.isConnected) return;
      switch (response.status) {
        case "saved":
          exported.textContent = t("vaultRestore.keyOnce", { key: response.recoveryKey });
          break;
        case "cancelled":
          exported.textContent = t("vaultRestore.exportCancelled");
          break;
        case "rejected":
          exported.textContent = t("vaultRestore.exportRejected");
          break;
        case "save_failed":
          exported.textContent = t("vaultRestore.exportFailed");
          break;
      }
    } catch (error) {
      if (!(error instanceof Error)) throw error;
      exported.textContent = t("vaultRestore.exportRejected");
    } finally {
      save.disabled = false;
    }
  };
  cancel.onclick = () => { key.value = ""; file.value = ""; bridge.lock(); };
  verify.onclick = async () => {
    const chosen = file.files?.[0];
    if (!chosen || !chosen.size || chosen.size > 8*1024*1024 || !key.value) { key.value=""; report.textContent=t("vaultRestore.checkInput"); return; }
    verify.disabled = true;
    projects.hidden = true;
    projects.replaceChildren();
    const secret = key.value; key.value = ""; file.value = "";
    try {
      const data = new Uint8Array(await chosen.arrayBuffer());
      if (!section.isConnected) return;
      const response = await bridge.previewBackup(generation, data, secret);
      if (!section.isConnected) return;
      if (response.status === "rejected") {
        report.textContent = t("vaultRestore.checkRejected");
        return;
      }
      report.textContent = [
        response.version === 1 ? t("vaultRestore.version1") : t("vaultRestore.version2"),
        t("vaultRestore.checkLimits"),
      ].join("\n");
      const placeholder = new Option(t("vaultRestore.chooseProject"), "", true, true);
      placeholder.disabled = true;
      projects.replaceChildren(placeholder, ...response.projects.map((project) => new Option(project, project)));
      projects.hidden = response.projects.length === 0;
    } catch { report.textContent = t("vaultRestore.checkFailed"); }
    finally { verify.disabled = false; }
  };
  const actions = document.createElement("div");
  actions.className = "actions";
  actions.append(verify, cancel);
  section.append(save, exported, note, labelled(t("vaultRestore.backupFile"), file), labelled(t("vaultRestore.backupKey"), key), actions, report, projects); return section;
}
