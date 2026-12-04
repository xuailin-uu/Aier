import { useMutation } from "@tanstack/react-query";
import { toast } from "sonner";

import { showSaveSuccessToast } from "../../components/ui";
import { commands } from "../../lib/ipc/bindings";
import { commandData, errorMessage } from "../local-terminal/ipc";

export function useSaveGeneratedImage() {
  return useMutation({
    mutationFn: (attachmentId: string) =>
      commandData(commands.saveAiGeneratedImage({ attachmentId })),
    onSuccess: (saved) => {
      if (saved) showSaveSuccessToast("图片已保存");
    },
    onError: (error) => toast.error("图片保存失败", { description: errorMessage(error) }),
  });
}
