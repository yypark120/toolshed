import { environment, open, showHUD } from "@raycast/api";

/** Shared body of every generated "open-<tool id>" command. */
export default async function openTool() {
  const id = environment.commandName.replace(/^open-/, "");
  try {
    await open(`toolshed://tool/${id}`);
  } catch {
    await showHUD("Toolshed isn't installed. Run ./build.sh release --install");
  }
}
