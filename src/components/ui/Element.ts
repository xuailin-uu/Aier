import ElementReactButton from "element-react/dist/npm/es6/src/button/Button.js";
import ElementReactCard from "element-react/dist/npm/es6/src/card/Card.js";
import ElementReactRadio from "element-react/dist/npm/es6/src/radio/Radio.js";
import type {
  ComponentType,
  CSSProperties,
  ReactNode,
  SyntheticEvent,
} from "react";

type ElementBaseProps = {
  className?: string;
  style?: CSSProperties;
};

type ElementButtonProps = ElementBaseProps & {
  "aria-label"?: string;
  children?: ReactNode;
  disabled?: boolean;
  loading?: boolean;
  nativeType?: "button" | "reset" | "submit";
  plain?: boolean;
  size?: "large" | "mini" | "small";
  title?: string;
  type?: "danger" | "info" | "primary" | "success" | "text" | "warning";
  onClick?: (event: SyntheticEvent<HTMLButtonElement>) => void;
};

type ElementCardProps = ElementBaseProps & {
  bodyStyle?: CSSProperties;
  children?: ReactNode;
  header?: ReactNode;
};

type ElementRadioProps = ElementBaseProps & {
  checked?: boolean;
  children?: ReactNode;
  disabled?: boolean;
  name?: string;
  value: boolean | number | string;
  onChange?: (value?: boolean | number | string) => void;
};

// Element React 1.4.34 predates React 19. Import only the standalone components
// that do not rely on removed string refs, findDOMNode, or legacy context.
export const ElementButton = ElementReactButton as unknown as ComponentType<ElementButtonProps>;
export const ElementCard = ElementReactCard as unknown as ComponentType<ElementCardProps>;
export const ElementRadio = ElementReactRadio as unknown as ComponentType<ElementRadioProps>;
