/// <reference types="vite/client" />

interface ImportMetaEnv {
  readonly VITE_ENABLE_PROBLEM_REPORT?: string;
  readonly VITE_PROBLEM_REPORT_EMAIL?: string;
  readonly VITE_PROBLEM_REPORT_GITHUB_REPO?: string;
  readonly VITE_BASE_PATH?: string;
  readonly VITE_ASSISTANT_URL?: string;
  readonly VITE_DOCS_URL?: string;
}

interface ImportMeta {
  readonly env: ImportMetaEnv;
}
