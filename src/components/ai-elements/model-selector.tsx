import { DialogCloseButton } from "../ui/DialogCloseButton";
import { Command } from "cmdk";
import { clsx } from "clsx";
import { Search } from "lucide-react";
import { Dialog } from "radix-ui";
import type { ComponentProps, ReactNode } from "react";

export type ModelSelectorProps = ComponentProps<typeof Dialog.Root>;

export function ModelSelector(props: ModelSelectorProps) {
  return <Dialog.Root {...props} />;
}

export type ModelSelectorTriggerProps = ComponentProps<typeof Dialog.Trigger>;

export function ModelSelectorTrigger(props: ModelSelectorTriggerProps) {
  return <Dialog.Trigger {...props} />;
}

export type ModelSelectorContentProps = ComponentProps<typeof Dialog.Content> & {
  title?: ReactNode;
  shouldFilter?: boolean;
  initialModelId?: string | null;
};

export function ModelSelectorContent({
  children,
  className,
  title = "选择模型",
  shouldFilter = true,
  initialModelId,
  ...props
}: ModelSelectorContentProps) {
  return (
    <Dialog.Portal>
      <Dialog.Overlay className="ai-element-model-selector__overlay" />
      <Dialog.Content
        aria-describedby={undefined}
        className={clsx("ai-element-model-selector__content", className)}
        {...props}
      >
        <Dialog.Title className="sr-only">{title}</Dialog.Title>
        <Command className="ai-element-model-selector__command" label="模型选择器"
          defaultValue={initialModelId ?? ""} shouldFilter={shouldFilter}>
          {children}
        </Command>
        <DialogCloseButton className="ai-element-model-selector__close" aria-label="关闭模型选择器" />
      </Dialog.Content>
    </Dialog.Portal>
  );
}

export type ModelSelectorInputProps = ComponentProps<typeof Command.Input>;

export function ModelSelectorInput({ className, ...props }: ModelSelectorInputProps) {
  return (
    <div className="ai-element-model-selector__input-wrapper">
      <Search aria-hidden="true" size={16} />
      <Command.Input
        className={clsx("ai-element-model-selector__input", className)}
        {...props}
      />
    </div>
  );
}

export type ModelSelectorListProps = ComponentProps<typeof Command.List>;

export function ModelSelectorList({ className, ...props }: ModelSelectorListProps) {
  return <Command.List className={clsx("ai-element-model-selector__list", className)} {...props} />;
}

export type ModelSelectorEmptyProps = ComponentProps<typeof Command.Empty>;

export function ModelSelectorEmpty({ className, ...props }: ModelSelectorEmptyProps) {
  return <Command.Empty className={clsx("ai-element-model-selector__empty", className)} {...props} />;
}

export type ModelSelectorGroupProps = ComponentProps<typeof Command.Group>;

export function ModelSelectorGroup({ className, ...props }: ModelSelectorGroupProps) {
  return <Command.Group className={clsx("ai-element-model-selector__group", className)} {...props} />;
}

export type ModelSelectorItemProps = ComponentProps<typeof Command.Item>;

export function ModelSelectorItem({ className, ...props }: ModelSelectorItemProps) {
  return <Command.Item className={clsx("ai-element-model-selector__item", className)} {...props} />;
}

export type ModelSelectorCapabilityProps = ComponentProps<"span">;

export function ModelSelectorCapability({ className, ...props }: ModelSelectorCapabilityProps) {
  return <span className={clsx("ai-element-model-selector__capability", className)} {...props} />;
}

export type ModelSelectorSeparatorProps = ComponentProps<typeof Command.Separator>;

export function ModelSelectorSeparator({ className, ...props }: ModelSelectorSeparatorProps) {
  return (
    <Command.Separator
      className={clsx("ai-element-model-selector__separator", className)}
      {...props}
    />
  );
}

export type ModelSelectorNameProps = ComponentProps<"span">;

export function ModelSelectorName({ className, ...props }: ModelSelectorNameProps) {
  return <span className={clsx("ai-element-model-selector__name", className)} {...props} />;
}
