// 에이전트 메시지의 마크다운 표시이다 (P3 §6.3). react-markdown 은 원시 HTML 을 그리지 않는다.
// 링크는 새 창으로 열어 main 의 setWindowOpenHandler 가 기본 브라우저로 넘기게 한다 (앱 화면은 이동하지 않는다).
import { memo, type ReactNode, useContext, useRef, useState } from "react";
import ReactMarkdown, { defaultUrlTransform, type Components } from "react-markdown";
import type { AkraReference } from "../../shared/akraReference";
import { t } from "../../shared/i18n";
import { isStorageReference, requestStorageEvidence } from "../storage/storageEvidence";
import { openableReference, requestAkraReference } from "./akraReferenceLink";
import { answerFile, AnswerFilesContext } from "./answerFile";
import { AnswerCode, AnswerNumber } from "./AnswerCode";
import { AnswerImage } from "./AnswerImage";
import { FileLink } from "./AnswerMedia";
import { koreanEmphasis } from "./koreanEmphasis";
import remarkGfm from "remark-gfm";

const COPIED_MS = 1500;

/**
 * 코드 블록과 그 줄 바꿈, 복사 단추이다 (plan 26 R2, Z6). 단추는 블록에 마우스를 올리면 보인다. 결과는 단추의 글로 알린다:
 * 이 파일은 화면 저장소를 읽지 않는다.
 */
function CodeBlock({ children }: { children?: ReactNode }) {
  const code = useRef<HTMLPreElement>(null);
  const [label, setLabel] = useState(t("common.copy"));
  const [wrap, setWrap] = useState(false);
  const copy = () => {
    const show = (text: string) => {
      setLabel(text);
      window.setTimeout(() => setLabel(t("common.copy")), COPIED_MS);
    };
    navigator.clipboard.writeText(code.current?.textContent ?? "").then(
      () => show(t("conversation.copiedNow")),
      () => show(t("common.failed")),
    );
  };
  return (
    <div className="code-block">
      <AnswerFilesContext.Provider value={null}><pre ref={code} className={wrap ? "wrapped" : undefined}>{children}</pre></AnswerFilesContext.Provider>
      <div className="code-tools">
        <button type="button" className="ghost" aria-pressed={wrap} onClick={() => setWrap(!wrap)} data-testid="code-wrap">{t("conversation.wrap")}</button>
        <button type="button" className="ghost" onClick={copy} data-testid="code-copy">{label}</button>
      </div>
    </div>
  );
}

const WRITTEN_NUMBER = /^#[1-9]\d{1,4}$/;

const REFERENCE_LABEL: Record<AkraReference["kind"], string> = {
  panel: t("conversation.openPanel"), review: t("conversation.showChange"), commit: t("conversation.showCommit"), task: t("conversation.showTask"), thread: t("common.openConversation"),
};

/**
 * 앱 안의 참조(`akra-storage:`, `akra:`)는 버튼이 된다. 누르면 App 이 그 위치를 연다. 모르거나 틀린 `akra:` 참조는
 * 보통 글이다. 파일은 편집기에서 열고, 웹 주소는 새 창으로 연다. 열 수 없는 주소는 링크로 보이지 않는다.
 */
function Link({ href, children }: { href?: string; children?: ReactNode }) {
  const local = useContext(AnswerFilesContext);
  // 링크 안의 그림은 대체 글로 둔다. 누르면 링크를 연다.
  const label = <AnswerFilesContext.Provider value={null}>{children}</AnswerFilesContext.Provider>;
  const internal = href?.startsWith("akra:") ?? false;
  const address = href?.startsWith("#") && local?.document !== undefined ? `${encodeURIComponent(local.document)}${href}` : href;
  if (isStorageReference(href)) {
    return <button type="button" className="storage-evidence-link" onClick={() => requestStorageEvidence(href)}>{t("conversation.showInTable")} · {children}</button>;
  }
  const reference = openableReference(href);
  if (reference) {
    return (
      <button type="button" className="akra-reference-link" title={href} onClick={() => requestAkraReference(reference)} data-testid="akra-reference-link">
        {REFERENCE_LABEL[reference.kind]} · {children}
      </button>
    );
  }
  if (internal) return <>{children}</>;
  // `[12절](#12)` 은 문서 안의 자리이다. 글이 번호 그대로일 때만 이슈이다.
  if (href && children === href && WRITTEN_NUMBER.test(href)) return <AnswerNumber number={href}>{label}</AnswerNumber>;
  if (/^https?:/i.test(href ?? "")) return <a href={href} target="_blank" rel="noreferrer">{label}</a>;
  const file = answerFile(address);
  if (!file) return <>{children}</>;
  if (!local) return <span title={file.line ? `${file.path}:${file.line}` : file.path} data-file={file.path}>{children}</span>;
  return <FileLink folder={local.folder} files={local.files} file={file}>{label}</FileLink>;
}

/** 이 PC 의 그림은 그리고, 나머지(웹의 그림, 영상, 읽지 못한 그림)는 링크로 둔다. 웹의 그림은 불러오지 않는다. */
function MarkdownImage({ src, alt }: { src?: string | undefined; alt?: string | undefined }) {
  const local = useContext(AnswerFilesContext);
  const path = answerFile(src)?.path;
  const name = alt || (path ?? src)?.split(/[\\/]/).at(-1) || t("conversation.picture");
  if (!local) return <span title={path ?? src}>{name}</span>;
  const link = <Link href={src ?? ""}>{name}</Link>;
  if (!path || !/\.(png|jpe?g|gif|webp)$/i.test(path)) return link;
  return <AnswerImage folder={local.folder} files={local.files} revision={local.revision} path={path} alt={name}>{link}</AnswerImage>;
}

const COMPONENTS: Components = {
  a: ({ href, children }) => <Link href={href}>{children}</Link>,
  pre: ({ children }) => <CodeBlock>{children}</CodeBlock>,
  code: ({ children, className }) => className ? <code className={className}>{children}</code> : <AnswerCode>{children}</AnswerCode>,
  img: ({ src, alt }) => <MarkdownImage src={src} alt={alt} />,
  // 넓은 표는 대화를 밀지 않고 자기 칸 안에서 옆으로 스크롤한다.
  table: ({ children }) => <div className="table-scroll"><table>{children}</table></div>,
};

// 모델이 그린 view 는 이미지를 그리지 않는다: 원격 주소를 읽지 않는다 (plan 36 §5.7). 대체 글만 남긴다.
const NO_IMAGE_COMPONENTS: Components = { ...COMPONENTS, img: ({ alt }) => <>{alt}</> };

// 앱 안의 참조는 누르는 때 열린 스레드에 묶인다. 다른 스레드의 글(저장한 보기)에서는 버튼으로 만들지 않고 글로만 둔다.
const TEXT_ONLY_INTERNAL = ({ href, children }: { href?: string; children?: ReactNode }) =>
  href?.startsWith("akra:") || isStorageReference(href) ? <>{children}</> : <Link href={href}>{children}</Link>;
const NO_IMAGE_NO_INTERNAL_COMPONENTS: Components = { ...NO_IMAGE_COMPONENTS, a: ({ href, children }) => TEXT_ONLY_INTERNAL({ href, children }) };
const NO_INTERNAL_COMPONENTS: Components = {
  ...COMPONENTS,
  a: ({ href, children }) => TEXT_ONLY_INTERNAL({ href, children }),
  img: ({ src, alt }) => src?.startsWith("akra:") || isStorageReference(src) ? <>{alt}</> : <MarkdownImage src={src} alt={alt} />,
};

type MarkdownNode = { type: string; value?: string; url?: string; children?: MarkdownNode[] };

/**
 * 글 안의 `#4420` 을 링크로 바꾼다. 링크와 코드 안은 그대로이다. 한 자리 수는 "#1 원인" 처럼 차례일 때가 많고, 여섯 자리와
 * 0 으로 시작하는 것은 색일 때가 많아서 뺀다.
 */
function issueNumbers() {
  return function walk(node: MarkdownNode): void {
    if (node.type === "link" || node.type === "linkReference") return;
    node.children = node.children?.flatMap((child) => {
      if (child.type !== "text") { walk(child); return [child]; }
      return child.value!.split(/((?<![\w/#&])#[1-9]\d{1,4}\b)/).flatMap((value, index): MarkdownNode[] =>
        value === "" ? [] : index % 2 === 1 ? [{ type: "link", url: value, children: [{ type: "text", value }] }] : [{ type: "text", value }]);
    });
  };
}

const REMARK_PLUGINS = [remarkGfm, koreanEmphasis, issueNumbers];

const BLOCK_PARENTS = new Set(["root", "blockquote", "listItem"]);

/** HTML 의 태그를 떼고 안의 글은 남긴다. 코드는 HTML 이 아니므로 그대로이다. `DOMParser` 의 문서는 스크립트를 실행하지 않는다. */
function htmlToText() {
  return function walk(node: MarkdownNode): void {
    node.children?.forEach((child, index) => {
      if (child.type !== "html") return walk(child);
      const text = { type: "text", value: new DOMParser().parseFromString(child.value ?? "", "text/html").body.textContent ?? "" };
      node.children![index] = BLOCK_PARENTS.has(node.type) ? { type: "paragraph", children: [text] } : text;
    });
  };
}
const TAGLESS_PLUGINS = [remarkGfm, koreanEmphasis, issueNumbers, htmlToText];

/**
 * 같은 텍스트면 다시 그리지 않는다. 완료된 메시지는 한 번만 파싱되고, 스트리밍 중인 메시지만 다시 파싱된다.
 * shortcut: 스트리밍 중에는 메시지 전체를 다시 파싱한다. 아주 긴 응답에서 느려지면 완료된 블록을 나눠 캐시한다.
 */
export const Markdown = memo(function Markdown({ text, images = true, internalLinks = true, tagless = false }: { text: string; images?: boolean; internalLinks?: boolean; /** HTML 태그를 글로 보이지 않는다. */ tagless?: boolean }) {
  const components = images ? (internalLinks ? COMPONENTS : NO_INTERNAL_COMPONENTS) : internalLinks ? NO_IMAGE_COMPONENTS : NO_IMAGE_NO_INTERNAL_COMPONENTS;
  return (
    <div className="markdown">
      <ReactMarkdown remarkPlugins={tagless ? TAGLESS_PLUGINS : REMARK_PLUGINS} components={components} urlTransform={(url, key) => url.startsWith("akra:") || isStorageReference(url) || ((key === "href" || key === "src") && answerFile(url)) ? url : defaultUrlTransform(url)}>
        {text}
      </ReactMarkdown>
    </div>
  );
});
