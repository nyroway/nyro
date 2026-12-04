import type { Locale } from "../lib/messages";
import { management } from "./management-copy";

const en = {
  ...management["en-US"],
  overview: "Overview", logs: "Logs", workspace: "Workspace", system: "System",
  gateway: "Local gateway", personal: "Personal workspace", refresh: "Refresh", menu: "Navigation",
  title: "Connect to OpenLynx", intro: "Use the endpoint and a client key in your app.",
  llmGateway: "LLM Gateway", mcpGateway: "MCP Gateway", endpoint: "Local endpoint",
  openaiBase: "OpenAI-compatible base URL", mcpEndpoint: "Streamable HTTP endpoint",
  copy: "Copy endpoint", copied: "Copied", copyManually: "Select and copy the endpoint above.",
  noServers: "No MCP servers configured", models: "Models", keys: "Keys",
  activity: "Gateway activity", days: "Last {n} days", requests: "Requests",
  measured: "Requests with usage", tokens: "Reported tokens", recent: "Recent requests", viewLogs: "View logs",
  requestsTitle: "Request logs", requestsInfo: "Inspect LLM and MCP requests, usage and results.",
  all: "All", search: "Search loaded requests", searchLogs: "Search logs", loaded: "{n} loaded", matches: "{n} matches",
  more: "Load older requests", loading: "Loading…", retry: "Retry", noRequests: "No requests yet",
  firstCall: "Requests appear here after a client calls the gateway.", noMatch: "No matching requests",
  failed: "Could not load data", access: "LLM & MCP gateway", details: "Request details", close: "Close",
  target: "Target", type: "Type", operation: "Operation", duration: "Duration", result: "Result", time: "Time",
  model: "Model", server: "Server", method: "Method", tool: "Tool", protocol: "Protocol",
  usage: "Usage state", input: "Input tokens", output: "Output tokens", total: "Total tokens",
  success: "Success", toolError: "Tool error", error: "Error", cancelled: "Cancelled", timeout: "Timeout",
  toolFailure: "The MCP tool reported an error in an HTTP success response.",
  missing: "The upstream did not report token usage.", partial: "Only the reported token counts are shown.",
  status: "HTTP status", locale: "Language",
};

export type Copy = typeof en;
const zh: Copy = {
  ...management["zh-CN"],
  overview: "概览", logs: "日志", workspace: "工作区", system: "系统",
  gateway: "本地网关", personal: "个人工作区", refresh: "刷新", menu: "导航",
  title: "连接到 OpenLynx", intro: "将端点和密钥填入你的客户端。",
  llmGateway: "LLM 网关", mcpGateway: "MCP 网关", endpoint: "本地端点",
  openaiBase: "OpenAI 兼容基础地址", mcpEndpoint: "Streamable HTTP 端点",
  copy: "复制地址", copied: "已复制", copyManually: "请选中并复制上方的地址。",
  noServers: "尚未配置 MCP 服务", models: "模型", keys: "密钥",
  activity: "网关用量", days: "近 {n} 天", requests: "请求数",
  measured: "已报告用量的请求", tokens: "已报告的 Token", recent: "最近请求", viewLogs: "查看日志",
  requestsTitle: "请求日志", requestsInfo: "查看 LLM 和 MCP 请求的用量、耗时与结果。",
  all: "全部", search: "搜索已加载的请求", searchLogs: "搜索日志", loaded: "已加载 {n} 条", matches: "匹配 {n} 条",
  more: "加载更早的请求", loading: "加载中…", retry: "重试", noRequests: "暂无请求",
  firstCall: "客户端调用网关后，请求将显示在这里。", noMatch: "没有匹配的请求",
  failed: "加载失败", access: "LLM 与 MCP 网关", details: "请求详情", close: "关闭",
  target: "请求目标", type: "类型", operation: "操作", duration: "耗时", result: "结果", time: "时间",
  model: "模型", server: "服务", method: "方法", tool: "工具", protocol: "协议",
  usage: "用量状态", input: "输入 Token", output: "输出 Token", total: "总 Token",
  success: "成功", toolError: "工具错误", error: "错误", cancelled: "已取消", timeout: "超时",
  toolFailure: "HTTP 请求成功，MCP 工具返回了错误。",
  missing: "上游未返回这次请求的 Token 用量。", partial: "仅显示上游已报告的 Token 数。",
  status: "HTTP 状态", locale: "语言",
};

export const copy: Record<Locale, Copy> = { "en-US": en, "zh-CN": zh };

export function count(value: number | null, locale: Locale) {
  return value === null ? "—" : value.toLocaleString(locale);
}
