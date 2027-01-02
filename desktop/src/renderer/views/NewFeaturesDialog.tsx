import { t } from "../../shared/i18n";
import { Icon } from "../design/icons";
import { Overlay } from "../design/Overlay";
import { toast, useUiStore } from "../session/uiStore";
import { dayLabel } from "./dotSend";
import { NEW_FEATURES, newerThan, type NewFeature } from "./newFeatures";

const SEEN = "akra.newFeaturesSeen";
/** 이 창을 열 때 처음 알린 기능이다. */
let fresh: readonly NewFeature[] = [];

/** 지난번에 연 빌드보다 새로운 기능이 있으면 한 번 알린다. */
export function announceNewFeatures(): void {
  if (NEW_FEATURES.length === 0) return;
  try {
    const next = newerThan(localStorage.getItem(SEEN), NEW_FEATURES);
    localStorage.setItem(SEEN, next.seen);
    if (next.fresh.length === 0) return;
    fresh = next.fresh;
  } catch {
    return; // 적지 못하면 켤 때마다 알리게 된다.
  }
  toast(t("views.newFeaturesCount", { count: fresh.length }), () => useUiStore.setState({ overlay: "new-features" }), t("common.show"));
}

export function NewFeaturesDialog() {
  const close = () => useUiStore.setState({ overlay: null });
  const rows = NEW_FEATURES.map((feature) => ({ ...feature, group: fresh.includes(feature) ? t("views.sinceLastBuild") : dayLabel(feature.at) }));
  return (
    <Overlay close={close}>
      <div className="dialog new-features" role="dialog" aria-modal="true" aria-label={t("views.newFeatures")} data-testid="new-features" onClick={(event) => event.stopPropagation()}>
        <header>
          <strong>{t("views.newFeatures")}</strong>
          <button type="button" className="icon-button" title={t("common.close")} onClick={close}>
            <Icon name="close" />
          </button>
        </header>
        {rows.length === 0 && <p className="muted">{t("views.newFeaturesNone")}</p>}
        {[...new Set(rows.map(({ group }) => group))].map((group) => (
          <section key={group}>
            <h3>{group}</h3>
            <ul>
              {rows.filter((row) => row.group === group).map(({ id, at, title }) => <li key={id} data-feature-at={at}>{title}</li>)}
            </ul>
          </section>
        ))}
      </div>
    </Overlay>
  );
}
