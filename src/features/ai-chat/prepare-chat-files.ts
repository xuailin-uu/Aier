export async function fileBase64(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    let settled = false;
    const finish = (callback: () => void) => {
      if (settled) return;
      settled = true;
      clearTimeout(timeout);
      callback();
    };
    const timeout = setTimeout(() => {
      finish(() => {
        reader.abort();
        reject(new Error("读取附件超时，请重试"));
      });
    }, 30_000);
    reader.onerror = () => finish(() => reject(new Error("无法读取附件")));
    reader.onabort = () => finish(() => reject(new Error("附件读取已取消")));
    reader.onload = () => {
      const result = typeof reader.result === "string" ? reader.result : "";
      const separator = result.indexOf(",");
      if (separator < 0) finish(() => reject(new Error("附件编码失败")));
      else finish(() => resolve(result.slice(separator + 1)));
    };
    try {
      reader.readAsDataURL(file);
    } catch (error) {
      finish(() => reject(error instanceof Error ? error : new Error("无法读取附件")));
    }
  });
}
