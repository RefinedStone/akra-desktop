/** 앱 안의 터미널에서 연 대화에 글을 넣는 함수이다. 넣었으면 true 이다. 키는 대화의 id 이다. */
export const conversationTerminals = new Map<string, (text: string) => boolean>();
