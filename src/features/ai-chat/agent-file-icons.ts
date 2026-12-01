import * as SiCss from "@icons-pack/react-simple-icons/icons/SiCss";
import * as SiDocker from "@icons-pack/react-simple-icons/icons/SiDocker";
import * as SiDotenv from "@icons-pack/react-simple-icons/icons/SiDotenv";
import * as SiFiles from "@icons-pack/react-simple-icons/icons/SiFiles";
import * as SiGit from "@icons-pack/react-simple-icons/icons/SiGit";
import * as SiGnubash from "@icons-pack/react-simple-icons/icons/SiGnubash";
import * as SiGo from "@icons-pack/react-simple-icons/icons/SiGo";
import * as SiHtml5 from "@icons-pack/react-simple-icons/icons/SiHtml5";
import * as SiJavascript from "@icons-pack/react-simple-icons/icons/SiJavascript";
import * as SiJson from "@icons-pack/react-simple-icons/icons/SiJson";
import * as SiMarkdown from "@icons-pack/react-simple-icons/icons/SiMarkdown";
import * as SiNpm from "@icons-pack/react-simple-icons/icons/SiNpm";
import * as SiOpenjdk from "@icons-pack/react-simple-icons/icons/SiOpenjdk";
import * as SiPnpm from "@icons-pack/react-simple-icons/icons/SiPnpm";
import * as SiPython from "@icons-pack/react-simple-icons/icons/SiPython";
import * as SiReact from "@icons-pack/react-simple-icons/icons/SiReact";
import * as SiRust from "@icons-pack/react-simple-icons/icons/SiRust";
import * as SiSass from "@icons-pack/react-simple-icons/icons/SiSass";
import * as SiSqlite from "@icons-pack/react-simple-icons/icons/SiSqlite";
import * as SiSvelte from "@icons-pack/react-simple-icons/icons/SiSvelte";
import * as SiSvg from "@icons-pack/react-simple-icons/icons/SiSvg";
import * as SiToml from "@icons-pack/react-simple-icons/icons/SiToml";
import * as SiTypescript from "@icons-pack/react-simple-icons/icons/SiTypescript";
import * as SiVuedotjs from "@icons-pack/react-simple-icons/icons/SiVuedotjs";
import * as SiXml from "@icons-pack/react-simple-icons/icons/SiXml";
import * as SiYaml from "@icons-pack/react-simple-icons/icons/SiYaml";

type FileIconSource = { default: typeof SiFiles.default; defaultColor: string };

const iconsByName = new Map<string, FileIconSource>([
  [".gitignore", SiGit], [".gitattributes", SiGit], [".gitmodules", SiGit],
  ["dockerfile", SiDocker], [".dockerignore", SiDocker],
  ["package.json", SiNpm], ["package-lock.json", SiNpm], [".npmrc", SiNpm],
  ["pnpm-lock.yaml", SiPnpm], ["pnpm-workspace.yaml", SiPnpm],
  ["tsconfig.json", SiTypescript],
]);

const iconsByExtension = new Map<string, FileIconSource>([
  ["ts", SiTypescript], ["cts", SiTypescript], ["mts", SiTypescript],
  ["js", SiJavascript], ["cjs", SiJavascript], ["mjs", SiJavascript],
  ["tsx", SiReact], ["jsx", SiReact], ["vue", SiVuedotjs], ["svelte", SiSvelte],
  ["json", SiJson], ["jsonc", SiJson], ["md", SiMarkdown], ["mdx", SiMarkdown],
  ["html", SiHtml5], ["htm", SiHtml5], ["css", SiCss], ["scss", SiSass], ["sass", SiSass],
  ["svg", SiSvg], ["yaml", SiYaml], ["yml", SiYaml], ["toml", SiToml], ["xml", SiXml],
  ["py", SiPython], ["pyi", SiPython], ["rs", SiRust], ["go", SiGo], ["java", SiOpenjdk],
  ["sh", SiGnubash], ["bash", SiGnubash], ["sqlite", SiSqlite], ["sqlite3", SiSqlite],
]);

// These glyphs use black in Simple Icons. Give them distinguishable theme colors.
const neutralIconColors = new Map<FileIconSource, string>([
  [SiJson, "var(--decorative-yellow)"],
  [SiMarkdown, "var(--decorative-purple)"],
  [SiOpenjdk, "var(--decorative-rose)"],
  [SiRust, "var(--decorative-amber)"],
]);

export function agentFileIcon(filename: string) {
  const name = filename.toLowerCase();
  const extension = name.includes(".") ? name.slice(name.lastIndexOf(".") + 1) : "";
  const source = name === ".env" || name.startsWith(".env.")
    ? SiDotenv
    : iconsByName.get(name) ?? iconsByExtension.get(extension) ?? SiFiles;
  return { Icon: source.default, color: neutralIconColors.get(source) ?? source.defaultColor };
}
