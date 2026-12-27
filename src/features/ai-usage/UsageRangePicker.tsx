import DatePicker from "antd/es/date-picker";
import zhCN from "antd/es/date-picker/locale/zh_CN";
import dayjs from "dayjs";
import "dayjs/locale/zh-cn";

import { ToggleGroup, ToggleGroupItem } from "../../components/ui/ToggleGroup";
import { usageRangeOptions, type AiUsageRange } from "./analytics-data";

export function UsageRangePicker({ range, label, onOpenChange, onChange }: {
  range: AiUsageRange;
  label: string;
  onOpenChange?: (open: boolean) => void;
  onChange: (range: AiUsageRange) => void;
}) {
  const custom = typeof range === "string" ? null : range.custom;
  return <>
    <ToggleGroup type="single" className="usage-range-group" aria-label={label}
      value={typeof range === "string" ? range : ""}
      onValueChange={value => {
        const preset = usageRangeOptions.find(option => option.value === value);
        if (preset) onChange(preset.value);
      }}>
      {usageRangeOptions.map(option => (
        <ToggleGroupItem key={option.value} value={option.value}>{option.label}</ToggleGroupItem>
      ))}
    </ToggleGroup>
    <DatePicker.RangePicker
      className="usage-date-range"
      classNames={{ popup: { root: "usage-date-popup" } }}
      locale={zhCN}
      placement="bottomRight"
      aria-label="自定义日期范围"
      placeholder={["开始日期", "结束日期"]}
      separator="至"
      format="YYYY-MM-DD"
      onOpenChange={open => onOpenChange?.(open)}
      value={custom ? [dayjs(custom.start), dayjs(custom.end)] : null}
      onChange={dates => {
        if (!dates) onChange("days7");
        else if (dates[0] && dates[1]) {
          onChange({ custom: { start: dates[0].format("YYYY-MM-DD"), end: dates[1].format("YYYY-MM-DD") } });
        }
      }}
    />
  </>;
}
