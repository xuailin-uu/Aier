import DatePicker from "antd/es/date-picker";
import zhCN from "antd/es/date-picker/locale/zh_CN";
import dayjs from "dayjs";
import "dayjs/locale/zh-cn";
import { Search } from "lucide-react";
import {
  ElementButton as Button, Popover, PopoverContent, PopoverTrigger,
  Select, SelectContent, SelectItem, SelectTrigger, SelectValue,
} from "../../components/ui";
import { SearchField } from "../../components/ui/SearchField";
import { documentStatuses, emptyDocumentFilters, uploadDocumentExtensions, type DocumentFilters } from "./document-model";

type Props = { filters: DocumentFilters; tags: string[]; onChange: (filters: DocumentFilters) => void };

export function DocumentSearch({ filters, tags, onChange }: Props) {
  const filtered = (Object.keys(emptyDocumentFilters) as (keyof DocumentFilters)[])
    .some(key => filters[key] !== emptyDocumentFilters[key]);
  const label = filtered ? "搜索与筛选文档，已筛选" : "搜索与筛选文档";
  return <Popover>
    <PopoverTrigger type="button" className="icon-button knowledge-document-search" aria-label={label} title={label} data-filtered={filtered}>
      <Search size={17} aria-hidden="true" />
    </PopoverTrigger>
    <PopoverContent className="knowledge-document-filters" aria-label="搜索与筛选文档" align="end" side="bottom">
      <SearchField aria-label="搜索文档名称" placeholder="搜索文档名称…" maxLength={200}
        value={filters.search} onValueChange={search => onChange({ ...filters, search })} />
      <div className="knowledge-document-selects">
        <Select value={filters.tag} onValueChange={tag => onChange({ ...filters, tag })}>
          <SelectTrigger aria-label="标签"><SelectValue /></SelectTrigger>
          <SelectContent>
            <SelectItem value="all">全部标签</SelectItem>
            {tags.map(tag => <SelectItem key={tag} value={`tag:${tag}`}>{tag}</SelectItem>)}
          </SelectContent>
        </Select>
        <Select value={filters.type} onValueChange={type => onChange({ ...filters, type })}>
          <SelectTrigger aria-label="类型"><SelectValue /></SelectTrigger>
          <SelectContent>
            <SelectItem value="all">全部类型</SelectItem>
            {uploadDocumentExtensions.map(type => <SelectItem key={type} value={type}>{type}</SelectItem>)}
          </SelectContent>
        </Select>
        <Select value={filters.status} onValueChange={status => onChange({ ...filters, status })}>
          <SelectTrigger aria-label="状态"><SelectValue /></SelectTrigger>
          <SelectContent>
            <SelectItem value="all">全部状态</SelectItem>
            {Object.entries(documentStatuses).map(([status, name]) => <SelectItem key={status} value={status}>{name}</SelectItem>)}
          </SelectContent>
        </Select>
      </div>
      <div className="knowledge-document-dates">
        <DatePicker.RangePicker locale={zhCN} allowEmpty={[true, true]} separator="至"
          placeholder={["更新开始日期", "更新结束日期"]}
          getPopupContainer={trigger => trigger.parentElement!}
          value={[filters.start ? dayjs(filters.start) : null, filters.end ? dayjs(filters.end) : null]}
          onChange={(_, [start, end]) => onChange({ ...filters, start, end })} />
        <Button className="settings-action" disabled={!filtered} onClick={() => onChange(emptyDocumentFilters)}>重置</Button>
      </div>
    </PopoverContent>
  </Popover>;
}
