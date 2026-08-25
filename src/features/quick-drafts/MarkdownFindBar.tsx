import { useEffect, useMemo, useRef, useState } from "react";
import { ChevronDown, ChevronUp, Replace, X } from "lucide-react";

type MarkdownFindBarProps = {
  onChange: (value: string) => void;
  onClose: () => void;
  value: string;
};

function positionsIn(value: string, query: string): number[] {
  if (!query) return [];
  const positions: number[] = [];
  const haystack = value.toLocaleLowerCase();
  const needle = query.toLocaleLowerCase();
  let offset = 0;
  while (offset <= haystack.length - needle.length) {
    const index = haystack.indexOf(needle, offset);
    if (index < 0) break;
    positions.push(index);
    offset = index + Math.max(needle.length, 1);
  }
  return positions;
}

export function MarkdownFindBar({ onChange, onClose, value }: MarkdownFindBarProps) {
  const inputRef = useRef<HTMLInputElement>(null);
  const [query, setQuery] = useState("");
  const [replacement, setReplacement] = useState("");
  const [activeIndex, setActiveIndex] = useState(0);
  const positions = useMemo(() => positionsIn(value, query), [query, value]);

  useEffect(() => {
    inputRef.current?.focus();
    inputRef.current?.select();
  }, []);

  useEffect(() => {
    if (activeIndex >= positions.length) setActiveIndex(Math.max(positions.length - 1, 0));
  }, [activeIndex, positions.length]);

  const move = (direction: -1 | 1) => {
    if (positions.length === 0) return;
    setActiveIndex((current) => (current + direction + positions.length) % positions.length);
  };

  const replaceCurrent = () => {
    const position = positions[activeIndex];
    if (position === undefined) return;
    onChange(value.slice(0, position) + replacement + value.slice(position + query.length));
  };

  const replaceAll = () => {
    if (!query) return;
    let next = value;
    for (const position of positions.slice().reverse()) {
      next = next.slice(0, position) + replacement + next.slice(position + query.length);
    }
    onChange(next);
  };

  return (
    <div className="quick-draft-find" role="search" onKeyDown={(event) => {
      if (event.key === "Escape") onClose();
      if (event.key === "Enter") move(event.shiftKey ? -1 : 1);
    }}>
      <label>
        <span className="sr-only">查找文本</span>
        <input ref={inputRef} value={query} placeholder="查找" onChange={(event) => {
          setQuery(event.target.value);
          setActiveIndex(0);
        }} />
      </label>
      <span className="quick-draft-find__count">
        {positions.length === 0 ? "无结果" : `${activeIndex + 1}/${positions.length}`}
      </span>
      <button type="button" title="上一个" aria-label="上一个匹配" onClick={() => move(-1)}>
        <ChevronUp size={14} />
      </button>
      <button type="button" title="下一个" aria-label="下一个匹配" onClick={() => move(1)}>
        <ChevronDown size={14} />
      </button>
      <label>
        <span className="sr-only">替换文本</span>
        <input value={replacement} placeholder="替换为" onChange={(event) => setReplacement(event.target.value)} />
      </label>
      <button type="button" title="替换当前" aria-label="替换当前" onClick={replaceCurrent}>
        <Replace size={14} />
      </button>
      <button className="quick-draft-find__replace-all" type="button" onClick={replaceAll}>全部替换</button>
      <button type="button" title="关闭" aria-label="关闭查找" onClick={onClose}><X size={14} /></button>
    </div>
  );
}
