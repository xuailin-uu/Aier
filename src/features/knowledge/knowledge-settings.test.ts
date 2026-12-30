import { describe, expect, it } from "vitest";
import type { KnowledgeSettings } from "../../lib/ipc/bindings";
import { defaultParser, embeddingDimension, knowledgePatch, validateKnowledgeSettings } from "./knowledge-settings";

function settings(): KnowledgeSettings {
  return {
    schemaVersion: 1,
    models: { llmModelId: null, embeddingModelId: null, rerankModelId: null, embeddingDimensions: null, embeddingConcurrency: 1, embeddingBatchSize: 32 },
    storage: { engine: null, dimensions: null, connectionUpdatedAt: null },
    parsing: {
      rules: [],
      minerU: {
        modelVersion: "auto",
        batchEnabled: true,
        batchSize: 10,
        isOcr: false,
        enableFormula: true,
        enableTable: true,
        language: "ch",
        pageRanges: null,
      },
    },
    chunking: { strategy: "auto", chunkSize: 512, overlap: 80, separators: ["\n\n", "。"], parentChild: false, parentSize: 4096, childSize: 384, generateQuestions: false, questionCount: 3, questionRequirements: "" },
  };
}

describe("知识库配置", () => {
  it("保存当前分组时不携带其他页面的修改", () => {
    const draft = settings();
    expect(knowledgePatch("models", draft)).toEqual({ section: "models", value: draft.models });
    expect(knowledgePatch("storage", draft)).toEqual({ section: "storage", value: draft.storage });
    expect(knowledgePatch("parsing", draft)).toEqual({ section: "parsing", value: draft.parsing });
    expect(knowledgePatch("chunking", draft)).toEqual({ section: "chunking", value: draft.chunking });
  });

  it("拦截维度、批次与分块边界冲突", () => {
    const draft = settings();
    expect(validateKnowledgeSettings(draft)).toBeNull();
    draft.models.embeddingBatchSize = 257;
    expect(validateKnowledgeSettings(draft)).toContain("批次");
    draft.models.embeddingBatchSize = 32;
    draft.models.embeddingDimensions = 1024;
    draft.storage.dimensions = 1536;
    expect(validateKnowledgeSettings(draft)).toContain("维度");
    draft.storage.dimensions = 1024;
    draft.chunking.overlap = draft.chunking.chunkSize;
    expect(validateKnowledgeSettings(draft)).toContain("重叠");
  });

  it("问题生成必须有 LLM，空分隔符和无效父子大小不可保存", () => {
    const draft = settings();
    draft.chunking.generateQuestions = true;
    expect(validateKnowledgeSettings(draft)).toContain("LLM");
    draft.models.llmModelId = "model";
    expect(validateKnowledgeSettings(draft)).toBeNull();
    draft.chunking.separators = [];
    expect(validateKnowledgeSettings(draft)).toContain("分隔符");
    draft.chunking.separators = ["。"];
    draft.chunking.parentSize = draft.chunking.childSize;
    expect(validateKnowledgeSettings(draft)).toContain("父块");
  });

  it("校验 MinerU 批量解析数量、语言与页码范围", () => {
    const draft = settings();
    draft.parsing.minerU = {
      modelVersion: "auto",
      batchEnabled: true,
      batchSize: 51,
      isOcr: false,
      enableFormula: true,
      enableTable: true,
      language: "ch",
      pageRanges: null,
    };
    expect(validateKnowledgeSettings(draft)).toContain("1–50");
    draft.parsing.minerU.batchSize = 50;
    draft.parsing.minerU.language = "invalid";
    expect(validateKnowledgeSettings(draft)).toContain("语言");
    draft.parsing.minerU.language = "en";
    draft.parsing.minerU.pageRanges = "1-2, 4--6";
    expect(validateKnowledgeSettings(draft)).toBeNull();
    draft.parsing.minerU.pageRanges = "abc";
    expect(validateKnowledgeSettings(draft)).toContain("页码范围");
  });
});

it("向量并发仅允许 1 至 16 的整数，显式 0 不回退", () => {
  const draft = settings();
  for (const limit of [1, 8, 16]) {
    draft.models.embeddingConcurrency = limit;
    expect(validateKnowledgeSettings(draft)).toBeNull();
    expect(knowledgePatch("models", draft).value).toMatchObject({ embeddingConcurrency: limit });
  }
  for (const limit of [0, -1, 1.5, 17, NaN]) {
    draft.models.embeddingConcurrency = limit;
    expect(validateKnowledgeSettings(draft)).toContain("并发数");
  }
});

it("优先保留已支持的维度，无维度时不虚构值", () => {
  expect(embeddingDimension([1024, 768], 768)).toBe(768);
  expect(embeddingDimension([1024, 768], 512)).toBe(1024);
  expect(embeddingDimension([], 512)).toBeNull();
});

it("图片和所有 PDF 默认 MinerU，Office 和其他文本默认 MarkItDown", () => {
  for (const kind of ["image", "pdf", "complexPdf", "scannedPdf"]) expect(defaultParser(kind)).toBe("mineru");
  for (const kind of ["doc", "docx", "pptx", "xlsx", "xls", "csv", "code", "html", "json", "jsonl", "xml", "md", "txt"]) expect(defaultParser(kind)).toBe("markitdown");
});
