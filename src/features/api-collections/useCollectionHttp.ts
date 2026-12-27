import { useEffect, useRef, useState } from "react";
import { skipToken, useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { readPageMetadata, runWorkspaceOperation } from "../../lib/workspace-resources";
import { useWorkspaceTabsStore } from "../../stores/workspace-tabs-store";
import { commands, type CaptureViewHandoff, type CollectionViewPosition, type CollectionHttpExecution, type CollectionWsSession } from "../../lib/ipc/bindings";
import { collectionData, collectionError, type CollectionEditorTab } from "./api";
import { ownCollectionObserver } from "./observer";
import { collectionHttpActive, collectionHttpKey, connectCollectionHttp } from "./http-api";

const emptyExecutions: CollectionHttpExecution[] = [];
const wsKey=["collection-ws","sessions"] as const;
const emptySockets:CollectionWsSession[]=[];
export function useCollectionHttp(restored: CollectionViewPosition | null) {
  const [observerId, setObserverId] = useState("");
  const [observed, setObserved] = useState(false);
  const previous = useRef(restored);
  const queryClient = useQueryClient();
  const metadata = useQuery<CollectionHttpExecution[]>({ queryKey: collectionHttpKey, queryFn: skipToken, initialData: [], gcTime: 0 });
  const sockets=useQuery<CollectionWsSession[]>({queryKey:wsKey,queryFn:skipToken,initialData:[],gcTime:0});
  const previousSockets=useRef<CollectionWsSession[]>([]);
  const [owner, setOwner] = useState("");
  const [generation, setGeneration] = useState(0);
  const [problem, setProblem] = useState(false);
  const lease = useRef<ReturnType<typeof connectCollectionHttp> | null>(null);
  const starts=useRef(new Map<string,Promise<unknown>>());
  function starting<T>(nodeId:string,run:()=>Promise<T>):Promise<T>{if(starts.current.has(nodeId))return Promise.reject(new Error("接口正在启动，请稍后重试。"));const pending=run();starts.current.set(nodeId,pending);void pending.finally(()=>{if(starts.current.get(nodeId)===pending)starts.current.delete(nodeId);}).catch(()=>undefined);return pending;}
  const runs = useRef<CollectionHttpExecution[]>([]);
  runs.current = metadata.data ?? emptyExecutions;
  useEffect(() => {
    let disposed = false;
    let reported = false;
    setOwner(""); setObserverId(""); setObserved(false); setProblem(false);
    queryClient.setQueryData(collectionHttpKey, []);
    queryClient.setQueryData(wsKey,[]);previousSockets.current=[];
    const connection = connectCollectionHttp(notice => {
      if (disposed) return;
      setObserved(true);
      const previous = new Map(runs.current.map(run => [run.executionId, run]));
      for (const run of notice.executions) {
        if (run.warning && !previous.get(run.executionId)?.warning) toast.warning(run.warning.message);
        if (run.state === "failed" && run.error && previous.get(run.executionId)?.state !== "failed") toast.error(run.error.message);
      }
      const oldSockets=new Map(previousSockets.current.map(socket=>[socket.sessionId,socket]));
      for(const socket of notice.websockets)if(socket.state==="failed"&&socket.error&&oldSockets.get(socket.sessionId)?.state!=="failed")toast.error(socket.error.message);
      previousSockets.current=notice.websockets;queryClient.setQueryData(wsKey,notice.websockets);
      runs.current = notice.executions;
      queryClient.setQueryData(collectionHttpKey, notice.executions);
    }, error => {
      if (disposed) return;
      setOwner(""); setProblem(true);
      if (!reported) { reported = true; toast.error(collectionError(error)); }
    }, previous.current);
    const startsSettled = () => Promise.allSettled([...starts.current.values()]);
    let unbind: (() => void) | undefined;
    lease.current = connection;
    void connection.ready.then(id => {
      if (!disposed && id) {
        setOwner(id);
        const observer = connection.observer();
        if (observer) unbind = ownCollectionObserver(observer, () => connection.close(startsSettled()));
        setObserverId(observer ?? "");
      }
    }).catch(() => undefined);
    return () => {
      disposed = true;
      unbind?.();
      if (lease.current === connection) lease.current = null;
      const view = readPageMetadata<CaptureViewHandoff | null>("/api", "position", null)?.collections;
      const retain = view?.observerId === connection.observer() && !!view && useWorkspaceTabsStore.getState().tabPaths.includes("/api");
      void runWorkspaceOperation("", () => connection.close(startsSettled(), retain))
        .catch(error => toast.error(collectionError(error)));
      queryClient.removeQueries({ queryKey: ["collection-http", "response"] });
      queryClient.removeQueries({queryKey:["collection-ws"]});
    };
  }, [generation, queryClient]);
  async function currentOwner() {
    const id = await lease.current?.ready;
    if (!id) throw new Error("请求通道尚未连接，请稍后重试。");
    return id;
  }
  return {
    sockets:sockets.data??emptySockets,
    startSocket:(tab:CollectionEditorTab)=>starting(tab.draft.node.id,async()=>{const ownerId=await currentOwner();const socket=await collectionData(commands.startApiCollectionWebsocket({ownerId,sessionId:crypto.randomUUID(),nodeId:tab.draft.node.id,expectedRevision:tab.saved.node.revision,url:tab.draft.url,configuration:tab.draft.configuration,followDebug:tab.draft.websocket?.followDebug??false}));previousSockets.current=[...previousSockets.current.filter(value=>value.nodeId!==socket.nodeId),socket];queryClient.setQueryData<CollectionWsSession[]>(wsKey,value=>{const previous=value?.find(value=>value.sessionId===socket.sessionId);if(previous&&previous.version>socket.version)return value;return [...(value??[]).filter(value=>value.nodeId!==socket.nodeId),socket];});return socket;}),
    stopSocket:async(sessionId:string)=>collectionData(commands.disconnectApiCollectionWebsocket(await currentOwner(),sessionId)),
    owner, observerId, observed, problem, executions: metadata.data ?? emptyExecutions,
    activeCount: (metadata.data ?? emptyExecutions).filter(run => collectionHttpActive(run.state)).length+(sockets.data??emptySockets).filter(socket=>["connecting","connected","closing"].includes(socket.state)).length,
    reconnect: () => { previous.current = null; setGeneration(value => value + 1); },
    start: (tab: CollectionEditorTab) => starting(tab.draft.node.id,async () => {
      const ownerId = await currentOwner();
      const execution = await collectionData(commands.startApiCollectionRequest({ ownerId, executionId: crypto.randomUUID(), nodeId: tab.draft.node.id, expectedRevision: tab.saved.node.revision, method: tab.draft.method, url: tab.draft.url, configuration: tab.draft.configuration, http: tab.draft.http }));
      queryClient.setQueryData<CollectionHttpExecution[]>(collectionHttpKey, value => {
        const previous = value?.find(run => run.executionId === execution.executionId);
        if (previous && previous.version > execution.version) return value;
        return [...(value ?? []).filter(run => run.nodeId !== execution.nodeId), execution];
      });
    }),
    stop: async (nodeId: string) => collectionData(commands.stopApiCollectionRequest(await currentOwner(), nodeId)),
    closeNode: async (nodeId: string) => {
      const connection=lease.current;
      await starts.current.get(nodeId)?.catch(()=>undefined);
      const ownerId = await connection?.ready;
      if (ownerId) {
        try { await collectionData(commands.closeApiCollectionRequest(ownerId, nodeId)); }
        catch (error) {
          if (!error || typeof error !== "object" || !("code" in error) || error.code !== "collection.channel_closed") throw error;
          await connection?.close();
          if(lease.current===connection){setOwner(""); setProblem(true);}
        }
      }
    },
    disconnect: async () => { await lease.current?.close(Promise.allSettled([...starts.current.values()])); runs.current = []; previousSockets.current=[];queryClient.setQueryData(collectionHttpKey, []);queryClient.setQueryData(wsKey,[]); setOwner(""); },
  };
}
