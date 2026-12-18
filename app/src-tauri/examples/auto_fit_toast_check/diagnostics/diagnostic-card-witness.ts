// 仅仓外诊断 WebView 使用。节点原样渲染，证明存于文档内存，不写属性、日志或存储。
type SnapshotMark = { sessionId: string; toastId: string; toastSeq: number; revision: number };
export type DiagnosticCardMark = readonly [string, string, number, number];

export function diagnosticCardMark(snapshot: SnapshotMark): DiagnosticCardMark {
  return [snapshot.sessionId, snapshot.toastId, snapshot.toastSeq, snapshot.revision];
}

const rendered = new WeakMap<Element, { mark: DiagnosticCardMark; alias: number }>();
let nextAlias = 0;

export function bindDiagnosticCard(node: Element | null, mark: DiagnosticCardMark | undefined): void {
  if (node === null) return;
  if (mark === undefined) {
    rendered.delete(node);
  } else {
    rendered.set(node, { mark, alias: ++nextAlias });
  }
}

// 请求中的身份仅用于与真实渲染绑定比较，结果只含匿名文档别名和匹配槽位。
Object.defineProperty(globalThis, "__awmDiagnosticCardWitness", {
  value(cards: readonly Element[], expected: readonly DiagnosticCardMark[]) {
    return cards.map((card) => {
      const bound = rendered.get(card);
      if (bound === undefined) return [2, 0];
      const slot = expected.findIndex((mark) => bound.mark.every((part, index) => part === mark[index]));
      return [slot < 0 ? 2 : slot, bound.alias];
    });
  },
});
