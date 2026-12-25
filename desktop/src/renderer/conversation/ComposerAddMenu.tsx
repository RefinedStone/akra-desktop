// 입력창의 "+" 이다 (plan 47): 파일과 줄, 이미지, 관련 문서를 한곳에서 붙인다. 닫으면 처음 목록으로 돌아간다.
import { type ReactNode, type RefObject, useEffect, useRef, useState } from "react";

import { Icon } from "../design/icons";
import { PopButton } from "../design/PopButton";
import { IMAGE_TYPES } from "./imageAttachments";

export interface AddMenuItems {
  /** 이미지를 고른 뒤에 부른다. */
  images(files: readonly File[]): void;
  /** 파일과 줄을 고르는 칸이다. 붙인 뒤에 `done` 을 부른다. */
  fileRange(done: () => void): ReactNode;
  /** 관련 문서를 확인하는 칸이다. 지금 보낼 수 없으면 null 이다. */
  documents: ReactNode | null;
}

function AddMenuBody({ items, close, chooseImages }: { items: AddMenuItems; close(): void; chooseImages(): void }) {
  const [view, setView] = useState<"list" | "file" | "documents">("list");
  // 문서와 함께 보내면 턴이 시작되어 이 칸이 없어진다. 그때 창도 닫는다.
  const finished = view === "documents" && !items.documents;
  useEffect(() => {
    if (finished) close();
  }, [finished]);
  if (view === "file") return items.fileRange(close);
  if (view === "documents" && items.documents) return items.documents;
  return <>
    <button type="button" className="pop-row" data-testid="add-file-range" onClick={() => setView("file")}><Icon name="file" size={14} />파일과 줄<span className="menu-hint">최대 8개</span></button>
    <button type="button" className="pop-row" data-testid="add-image" onClick={() => { chooseImages(); close(); }}><Icon name="paperclip" size={14} />이미지<span className="menu-hint">붙여넣기도 됨</span></button>
    <button type="button" className="pop-row" data-testid="add-documents" disabled={!items.documents} title={items.documents ? undefined : "턴이 끝난 뒤 보낼 수 있습니다"} onClick={() => setView("documents")}><Icon name="book" size={14} />관련 문서<span className="menu-hint">이슈, 문서</span></button>
  </>;
}

function ImagePicker({ picker, choose }: { picker: RefObject<HTMLInputElement | null>; choose: AddMenuItems["images"] }) {
  return <input ref={picker} type="file" accept={IMAGE_TYPES.join(",")} multiple hidden data-testid="image-picker" onChange={(event) => {
    choose([...(event.target.files ?? [])]);
    event.target.value = "";
  }} />;
}

/** 새 스레드 화면의 것이다. 파일과 줄, 관련 문서는 열린 대화가 있어야 붙일 수 있다. */
export function AddImageButton({ images, disabled }: { images: AddMenuItems["images"]; disabled: boolean }) {
  const picker = useRef<HTMLInputElement>(null);
  return <>
    <ImagePicker picker={picker} choose={images} />
    <button type="button" className="icon-button" title="이미지 붙이기" aria-label="이미지 붙이기" disabled={disabled} onClick={() => picker.current?.click()}><Icon name="paperclip" /></button>
  </>;
}

export function ComposerAddMenu({ items, disabled }: { items: AddMenuItems; disabled: boolean }) {
  const picker = useRef<HTMLInputElement>(null);
  return <>
    <ImagePicker picker={picker} choose={items.images} />
    <PopButton testId="composer-add" title="자료 붙이기" className="icon-button" disabled={disabled} label={<Icon name="plus" />}>
      {(close) => <AddMenuBody items={items} close={close} chooseImages={() => picker.current?.click()} />}
    </PopButton>
  </>;
}
