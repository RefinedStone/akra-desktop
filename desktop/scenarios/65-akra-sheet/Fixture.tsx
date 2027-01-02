import { useEffect, type ReactNode } from "react";
import { installAkraSurface } from "../../src/renderer/akra/akraSurface";
import { createFixtureGateway } from "./fixtureGateway";

export function Fixture({ stage, children }: { stage: string; children?: ReactNode }) {
  useEffect(() => {
    if (stage === "off") return;
    const gateway = createFixtureGateway(stage);
    window.__akraSheetFixture = gateway;
    const dispose = installAkraSurface(gateway.source);
    return () => { dispose(); delete window.__akraSheetFixture; };
  }, [stage]);
  return children;
}
