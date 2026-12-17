import { RangeSet, type Range } from "@codemirror/state";
import { Decoration, GutterMarker, ViewPlugin, gutter, type EditorView, type ViewUpdate } from "@codemirror/view";
import { codeLineTone, type CodeLineTone } from "../../lib/code-line";

class LineMark extends GutterMarker {
  override readonly elementClass: string;
  constructor(tone: CodeLineTone) {
    super();
    this.elementClass = "code-line-" + tone;
  }
}
const markers = {
  added: new LineMark("added"),
  removed: new LineMark("removed"),
  highlight: new LineMark("highlight"),
};

function visibleMarks(view: EditorView, diff: boolean) {
  const lines: Range<Decoration>[] = [];
  const numbers: Range<GutterMarker>[] = [];
  const doc = view.state.doc;
  let last = -1;
  for (const { from, to } of view.visibleRanges) {
    for (let pos = from; pos <= to; ) {
      const line = doc.lineAt(pos);
      pos = line.to + 1;
      if (line.from === last) continue;
      last = line.from;
      const tone = codeLineTone(line.text, diff);
      if (!tone) continue;
      const marker = markers[tone];
      numbers.push(marker.range(line.from));
      lines.push(Decoration.line({ class: marker.elementClass }).range(line.from));
    }
  }
  return { lines: Decoration.set(lines), numbers: RangeSet.of(numbers) };
}

// No document rewrites or full-buffer scans. Unified merges own their own gutter.
export function codeLineMarks(name: string) {
  const diff = /\.(diff|patch)$/iu.test(name);
  const marks = ViewPlugin.fromClass(class {
    value;
    constructor(view: EditorView) { this.value = visibleMarks(view, diff); }
    update(update: ViewUpdate) {
      if (update.docChanged || update.viewportChanged) this.value = visibleMarks(update.view, diff);
    }
  }, { decorations: plugin => plugin.value.lines });
  return [marks, gutter({
    class: "cm-codeMarks",
    markers: view => view.plugin(marks)?.value.numbers ?? RangeSet.empty,
  })];
}
