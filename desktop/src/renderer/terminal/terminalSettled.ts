// 앱 안의 터미널에서 한 일은 창으로 돌아오는 일이 없다. Enter 뒤에 출력이 잠잠해질 때마다 알려서, 폴더와 GitHub 를 보이는 곳이
// 다시 읽게 한다. 명령이 끝났는지는 모른다: 셸마다 다르고, Windows 의 pty 는 앞에 도는 프로그램을 알려 주지 않는다.
const QUIET_MS = 1_000;
/** shortcut: Enter 뒤 이보다 오래 도는 명령의 끝은 모른다. 셸이 명령의 끝을 알리게 되면 바꾼다. */
const WATCH_MS = 10 * 60_000;
const SETTLED = "akra:terminal-settled";

/** `first` 는 Enter 뒤에 처음 잠잠해진 것이다. 출력이 이어지는 프로그램은 그 뒤에도 여러 번 알린다. */
export function whenTerminalSettles(run: (first: boolean) => void): () => void {
  const listener = (event: Event) => run((event as CustomEvent<boolean>).detail);
  window.addEventListener(SETTLED, listener);
  return () => window.removeEventListener(SETTLED, listener);
}

/** 터미널 하나의 입력과 출력을 본다. */
export function watchCommands() {
  let entered = -Infinity, first = false;
  let timer: ReturnType<typeof setTimeout> | undefined;
  return {
    input(data: string) {
      // 다른 글자는 감시를 끊지 않는다: 앞 명령이 도는 중에 다음 명령을 칠 수 있다. 그래서 되울린 글자도 명령의 출력처럼 알린다.
      if (!data.includes("\r")) return;
      entered = Date.now();
      first = true;
    },
    output() {
      if (Date.now() - entered > WATCH_MS) return;
      clearTimeout(timer);
      timer = setTimeout(() => {
        window.dispatchEvent(new CustomEvent(SETTLED, { detail: first }));
        first = false;
      }, QUIET_MS);
    },
    stop: () => clearTimeout(timer),
  };
}
