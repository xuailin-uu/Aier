import type { FormEventHandler, ReactNode } from "react";
import { ResizableHandle, ResizablePanel, ResizablePanelGroup } from "../../components/ui";

export function CollectionHttpLayout({ address, request, response, onSubmit }: {
  address: ReactNode;
  request: ReactNode;
  response: ReactNode;
  onSubmit?: FormEventHandler<HTMLFormElement>;
}) {
  return <>
    <form className="collection-request-address collection-http-address" onSubmit={onSubmit ?? (event => event.preventDefault())}>
      {address}
    </form>
    <ResizablePanelGroup className="collection-http-panels" orientation="horizontal">
      <ResizablePanel defaultSize="60%" minSize="40%"><div className="collection-http-request">{request}</div></ResizablePanel>
      <ResizableHandle aria-label="调整请求与响应宽度" />
      <ResizablePanel defaultSize="40%" minSize="25%">{response}</ResizablePanel>
    </ResizablePanelGroup>
  </>;
}
