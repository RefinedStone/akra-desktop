import assert from "node:assert/strict";
import { writeFile } from "node:fs/promises";

async function beforeDeadline(promise, deadline, stage) {
  const remaining = deadline - performance.now();
  if (remaining <= 0) throw new Error(stage + ": hidden capture deadline exceeded");
  let timer;
  try {
    return await Promise.race([promise, new Promise((_, reject) => {
      timer = setTimeout(() => reject(new Error(stage + ": hidden capture deadline exceeded")), remaining);
    })]);
  } finally { clearTimeout(timer); }
}

// Preserve the screenshot options used by these specs without invoking CDP capture.
// The returned renderer handle restores temporary caret styles and infinite animations.
function prepareCapture(page, animations, caret) {
  return page.evaluateHandle(({ animations, caret }) => {
    const roots = [document];
    for (const root of roots) {
      for (const element of root.querySelectorAll("*")) if (element.shadowRoot) roots.push(element.shadowRoot);
    }
    const carets = new Map();
    const paused = new Set();
    const listeners = [];
    const restore = () => {
      for (const [root, settle] of listeners) {
        root.removeEventListener("transitionrun", settle);
        root.removeEventListener("animationstart", settle);
      }
      for (const [element, { value, priority }] of carets) element.style.setProperty("caret-color", value, priority);
      for (const animation of paused) { try { animation.play(); } catch {} }
    };
    try {
      for (const root of roots) {
        if (caret === "hide") {
          for (const element of root.querySelectorAll("input,textarea,[contenteditable]")) {
            carets.set(element, { value: element.style.getPropertyValue("caret-color"), priority: element.style.getPropertyPriority("caret-color") });
            element.style.setProperty("caret-color", "transparent", "important");
          }
        }
        if (animations === "disabled") {
          const settle = () => {
            for (const animation of root.getAnimations()) {
              if (!animation.effect || animation.playbackRate === 0 || paused.has(animation)) continue;
              try {
                if (Number.isFinite(animation.effect.getComputedTiming().endTime)) animation.finish();
                else { animation.cancel(); paused.add(animation); }
              } catch {}
            }
          };
          listeners.push([root, settle]);
          root.addEventListener("transitionrun", settle);
          root.addEventListener("animationstart", settle);
          settle();
        }
      }
      return restore;
    } catch (error) { restore(); throw error; }
  }, { animations, caret });
}

async function restoreCapture(preparation, stage) {
  const deadline = performance.now() + 3000;
  try { await beforeDeadline(preparation.evaluate(restore => restore()), deadline, stage + " restore"); }
  finally { await beforeDeadline(preparation.dispose(), deadline, stage + " dispose"); }
}

// firstWindow() has already returned: this observes the earliest owned BrowserWindow
// capture here, not visibility before the observer was attached. Never force it hidden.
export async function observeHiddenWindow(application, page) {
  const window = await application.browserWindow(page);
  const observation = await window.evaluateHandle(window => {
    const state = { window, windowId: window.id, initiallyVisible: window.isVisible(), showEvents: 0 };
    window.on("show", () => { state.showEvents += 1; });
    return state;
  });
  const assertHidden = async (stage) => {
    const state = await observation.evaluate(({ window, windowId, initiallyVisible, showEvents }) => {
      const destroyed = window.isDestroyed();
      return { windowId, initiallyVisible, showEvents, destroyed, visible: destroyed ? null : window.isVisible() };
    });
    assert.equal(state.initiallyVisible, false, stage + ": the captured window must start hidden");
    assert.equal(state.destroyed, false, stage + ": the observed window must still exist");
    assert.equal(state.showEvents, 0, stage + ": the observed window must never emit show");
    assert.equal(state.visible, false, stage + ": the observed window must remain hidden");
    console.log("HIDDEN " + JSON.stringify({ stage, ...state }));
  };
  const captureViewport = async ({ path, stage, animations = "allow", caret = "hide", timeout = 30_000 }) => {
    const deadline = performance.now() + timeout;
    const preparing = prepareCapture(page, animations, caret);
    let preparation;
    let metadata;
    try {
      preparation = await beforeDeadline(preparing, deadline, stage + " preparation");
      await beforeDeadline(page.evaluate(() => document.fonts.ready.then(() => {
        document.documentElement.getBoundingClientRect();
      })), deadline, stage + " fonts");
      const capture = await beforeDeadline(window.evaluate(async window => {
        const image = await window.webContents.capturePage(undefined, { stayHidden: true });
        const size = image.getSize();
        if (image.isEmpty() || size.width <= 0 || size.height <= 0) throw new Error("Hidden native capture returned an empty image");
        return { window: window.getBounds(), zoom: window.webContents.getZoomFactor(), image: size, png: image.toPNG().toString("base64") };
      }), deadline, stage + " native capture");
      const png = Buffer.from(capture.png, "base64");
      assert.ok(png.length > 24 && png.subarray(0, 8).equals(Buffer.from([137, 80, 78, 71, 13, 10, 26, 10])), stage + ": native capture must contain a PNG");
      const pngSize = { width: png.readUInt32BE(16), height: png.readUInt32BE(20) };
      assert.ok(pngSize.width > 0 && pngSize.height > 0, stage + ": PNG dimensions must be positive");
      await beforeDeadline(writeFile(path, png), deadline, stage + " write");
      const { png: _, ...captured } = capture;
      metadata = { ...captured, pngSize };
    } finally {
      if (preparation) await restoreCapture(preparation, stage);
      // A timed-out preparation can still finish. Restore its owned page if it does;
      // the spec's existing finally closes the owned app after any capture timeout.
      else void preparing.then(handle => restoreCapture(handle, stage)).catch(error => console.error(error));
    }
    await beforeDeadline(assertHidden(stage), deadline, stage + " hidden assertion");
    return metadata;
  };
  await assertHidden("initial owned window");
  return { window, assertHidden, captureViewport };
}

/** 숨긴 창은 1초에 한 번만 그릴 때가 있다. 프레임을 받는 곳이 있으면 보이는 창처럼 계속 그린다. */
export function drawAlways(app) {
  return app.evaluate(({ BrowserWindow }) => {
    const { webContents } = BrowserWindow.getAllWindows()[0];
    webContents.setBackgroundThrottling(false);
    webContents.beginFrameSubscription(false, () => {});
  });
}
