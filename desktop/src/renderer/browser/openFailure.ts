import { t } from "../../shared/i18n";
import type { BrowserFailure } from "../../shared/bridge";

/** 페이지를 열지 못한 까닭을 사람의 말로 쓴다. 모르는 까닭은 Chromium 의 이름 그대로 쓴다. */
export function openFailure({ code, url }: BrowserFailure): string {
  const host = URL.parse(url)?.host ?? url;
  if (code === "ERR_CONNECTION_REFUSED") return t("browser.refused", { host });
  if (code === "ERR_NAME_NOT_RESOLVED") return t("browser.notFound", { host });
  if (code === "ERR_INTERNET_DISCONNECTED") return t("browser.offline");
  if (/TIMED_OUT$|^ERR_EMPTY_RESPONSE$/.test(code)) return t("browser.noAnswer", { host });
  if (code.startsWith("ERR_CERT_")) return t("browser.certificate", { host });
  // Chromium 의 까닭은 모두 `ERR_` 로 시작한다. 나머지는 페이지의 프로세스가 끝난 까닭이다.
  if (!code.startsWith("ERR_")) return t("browser.pageCrashed");
  return t("browser.openFailed", { reason: `${code} (${url})` });
}
