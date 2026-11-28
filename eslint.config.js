import eslint from "@eslint/js";
import { defineConfig, globalIgnores } from "eslint/config";
import reactHooks from "eslint-plugin-react-hooks";
import reactRefresh from "eslint-plugin-react-refresh";
import tseslint from "typescript-eslint";

const visibleLoadingCopy = /^(?:loading|opening)\s+\S/i;
const contentProps = new Set(["children", "description", "placeholder", "resultLabel", "title"]);

function hidesText(node) {
  const classes = node.openingElement.attributes.find(
    (attribute) => attribute.type === "JSXAttribute" && attribute.name.name === "className",
  );
  return classes?.value?.type === "Literal" && /(?:^|\s)sr-only(?:\s|$)/.test(classes.value.value);
}

function isVisibleContent(node) {
  for (let parent = node.parent; parent; parent = parent.parent) {
    switch (parent.type) {
      case "ConditionalExpression":
      case "LogicalExpression":
      case "TemplateLiteral":
      case "JSXExpressionContainer":
      case "JSXFragment":
        break;
      case "JSXAttribute":
        return contentProps.has(parent.name.name);
      case "JSXElement":
        return !hidesText(parent);
      default:
        return false;
    }
  }
  return false;
}

const noVisibleLoadingCopy = {
  meta: {
    schema: [],
    messages: { useStatus: "Use a loading indicator with an accessible label for routine waits." },
  },
  create(context) {
    function check(node, value) {
      if (
        typeof value === "string" &&
        visibleLoadingCopy.test(value.trimStart()) &&
        isVisibleContent(node)
      ) {
        context.report({ node, messageId: "useStatus" });
      }
    }
    return {
      JSXText: (node) => check(node, node.value),
      Literal: (node) => check(node, node.value),
      TemplateElement(node) {
        if (node === node.parent.quasis[0]) check(node, node.value.cooked);
      },
    };
  },
};

export default defineConfig([
  globalIgnores([
    "dist",
    "website/build",
    "website/.docusaurus",
    "coverage",
    "src-tauri/target",
    ".agent-work",
    ".planning",
    ".project",
    ".scratch",
  ]),
  {
    files: ["**/*.{ts,tsx}"],
    extends: [
      eslint.configs.recommended,
      tseslint.configs.recommended,
      reactHooks.configs.flat.recommended,
      reactRefresh.configs.vite,
    ],
    languageOptions: {
      ecmaVersion: 2022,
    },
  },
  {
    files: ["src/**/*.tsx"],
    ignores: ["**/*.test*.tsx"],
    plugins: { archeion: { rules: { "no-visible-loading-copy": noVisibleLoadingCopy } } },
    rules: { "archeion/no-visible-loading-copy": "error" },
  },
]);
