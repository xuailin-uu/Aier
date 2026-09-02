import type {
  TranslationConfigurationStatus,
  TranslationProviderConfig,
  TranslationProviderKind,
  TranslationProviderTestStatus,
} from "../../lib/ipc/bindings";

export const translationSettingsQueryKey = ["ai", "translation-settings"] as const;

export function translationProviderLabel(provider: TranslationProviderKind): string {
  switch (provider) {
    case "tencent":
      return "腾讯翻译";
    case "baidu":
      return "百度翻译";
    case "youdao":
      return "有道翻译";
    case "aliyun":
      return "阿里云翻译";
  }
}

export function translationProviderDescription(provider: TranslationProviderKind): string {
  switch (provider) {
    case "tencent":
      return "腾讯云机器翻译 TextTranslate 接口";
    case "baidu":
      return "百度翻译开放平台通用文本翻译接口";
    case "youdao":
      return "有道智云文本翻译 v3 签名接口";
    case "aliyun":
      return "阿里云机器翻译通用版接口";
  }
}

export function translationConfigurationStatusLabel(
  status: TranslationConfigurationStatus,
): string {
  switch (status) {
    case "unconfigured":
      return "未配置";
    case "pendingTest":
      return "待测试";
    case "ready":
      return "配置成功";
    case "error":
      return "配置异常";
  }
}

export function translationTestStatusLabel(status: TranslationProviderTestStatus): string {
  switch (status) {
    case "untested":
      return "尚未测试";
    case "success":
      return "测试成功";
    case "authenticationFailed":
      return "鉴权失败";
    case "quotaExceeded":
      return "余额或配额不足";
    case "timeout":
      return "接口超时";
    case "unsupportedLanguage":
      return "不支持语言";
    case "unavailable":
      return "服务不可用";
  }
}

export function eligibleTranslationProviders(
  providers: readonly TranslationProviderConfig[],
): TranslationProviderConfig[] {
  return providers.filter(
    (provider) =>
      provider.enabled && provider.configured && provider.testStatus === "success",
  );
}

export function translationStatusTone(
  status: TranslationProviderTestStatus,
): "untested" | "success" | "failed" {
  if (status === "success") return "success";
  if (status === "untested") return "untested";
  return "failed";
}
