import { ArrowDownWideNarrow, Columns2, Ellipsis, Grid2X2, List, ListTree, SquareStack } from "lucide-react";

import {
  DropdownMenu,
  DropdownMenuCheckboxItem,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
  ToggleGroup,
  ToggleGroupItem,
} from "../../components/ui";
import { pathBreadcrumbs, type FileSortOption, type FileViewPreference } from "./model";

const sorts = [
  ["nameAsc", "名称 · A 到 Z"],
  ["nameDesc", "名称 · Z 到 A"],
  ["modifiedDesc", "修改时间 · 从新到旧"],
  ["modifiedAsc", "修改时间 · 从旧到新"],
  ["sizeDesc", "大小 · 从大到小"],
  ["sizeAsc", "大小 · 从小到大"],
] as const;

type Props = {
  path: string;
  view: FileViewPreference;
  tree: boolean;
  showNext: boolean;
  sort: FileSortOption;
  showHidden: boolean;
  onNavigate: (path: string) => void;
  onView: (value: FileViewPreference) => void;
  onTree: (value: boolean) => void;
  onNext: (value: boolean) => void;
  onSort: (value: FileSortOption) => void;
  onToggleHidden: () => void;
};

export function FileViewControls(props: Props) {
  const levels = pathBreadcrumbs(props.path);
  const sortTitle = sorts.find(([value]) => value === props.sort)?.[1];
  return (
    <div className="file-view-controls" role="group" aria-label="目录显示选项">
      <ToggleGroup
        type="single"
        className="file-view-switch"
        aria-label="显示方式"
        value={props.tree ? "list" : props.view}
        onValueChange={(value) => {
          if (value === "auto" || value === "grid" || value === "list") props.onView(value);
        }}
      >
        <ToggleGroupItem value="auto" title={props.tree ? "自动（切换到分栏）" : "自动"} aria-label="自动显示">
          <SquareStack size={16} aria-hidden="true" />
        </ToggleGroupItem>
        <ToggleGroupItem value="grid" title="大图标（使用分栏，超过 200 项时使用虚拟列表）" aria-label="大图标">
          <Grid2X2 size={16} aria-hidden="true" />
        </ToggleGroupItem>
        <ToggleGroupItem value="list" title="列表" aria-label="列表">
          <List size={16} aria-hidden="true" />
        </ToggleGroupItem>
      </ToggleGroup>
      <ToggleGroup
        type="single"
        className="file-view-switch"
        aria-label="展开方式"
        value={props.tree ? "tree" : "columns"}
        onValueChange={(value) => {
          if (value) props.onTree(value === "tree");
        }}
      >
        <ToggleGroupItem value="columns" title="分栏" aria-label="分栏">
          <Columns2 size={16} aria-hidden="true" />
        </ToggleGroupItem>
        <ToggleGroupItem value="tree" title="树状（在列表中展开）" aria-label="树状">
          <ListTree size={16} aria-hidden="true" />
        </ToggleGroupItem>
      </ToggleGroup>
      <DropdownMenu>
        <DropdownMenuTrigger asChild>
          <button type="button" className="icon-button" aria-label="排序方式" title={"排序方式 · " + sortTitle}>
            <ArrowDownWideNarrow size={16} aria-hidden="true" />
          </button>
        </DropdownMenuTrigger>
        <DropdownMenuContent align="end" className="file-manager-scroll-surface">
          <DropdownMenuRadioGroup value={props.sort} onValueChange={(value) => props.onSort(value as FileSortOption)}>
            {sorts.map(([value, label]) => (
              <DropdownMenuRadioItem key={value} value={value} indicator="check">
                {label}
              </DropdownMenuRadioItem>
            ))}
          </DropdownMenuRadioGroup>
        </DropdownMenuContent>
      </DropdownMenu>
      <DropdownMenu>
        <DropdownMenuTrigger asChild>
          <button type="button" className="icon-button" aria-label="更多" title="更多">
            <Ellipsis size={16} aria-hidden="true" />
          </button>
        </DropdownMenuTrigger>
        <DropdownMenuContent align="end" className="file-manager-scroll-surface file-level-menu">
          <DropdownMenuCheckboxItem checked={props.showHidden} onCheckedChange={props.onToggleHidden}>
            显示隐藏的项目
          </DropdownMenuCheckboxItem>
          {!props.tree && (
            <>
              <DropdownMenuSeparator />
              <DropdownMenuLabel>分栏显示</DropdownMenuLabel>
              <DropdownMenuRadioGroup
                value={props.showNext ? "next" : "one"}
                onValueChange={(value) => props.onNext(value === "next")}
              >
                <DropdownMenuRadioItem value="one" indicator="check">仅当前目录</DropdownMenuRadioItem>
                <DropdownMenuRadioItem value="next" indicator="check">当前目录和下一级</DropdownMenuRadioItem>
              </DropdownMenuRadioGroup>
            </>
          )}
          <DropdownMenuSeparator />
          <DropdownMenuLabel>目录层级</DropdownMenuLabel>
          {levels.map((level, index) => (
            <DropdownMenuItem
              key={level.path}
              title={level.path}
              disabled={index === levels.length - 1}
              onSelect={() => props.onNavigate(level.path)}
            >
              <span>{index + 1} · {level.label}</span>
            </DropdownMenuItem>
          ))}
        </DropdownMenuContent>
      </DropdownMenu>
    </div>
  );
}
