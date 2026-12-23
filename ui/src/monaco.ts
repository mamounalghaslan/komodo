import * as monaco from "monaco-editor";
import { configureMonacoYaml } from "monaco-yaml";

/**
 * Configures Monaco for Komodo. Run once, when the first editor mounts
 * (components/monaco-editor.tsx), not awaited by it.
 */
export default async function initMonaco() {
  configureMonacoYaml(monaco);
}
