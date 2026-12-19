import { LaunchProps, open } from "@raycast/api";

/** Hands the query to Toolshed's own search (synonyms, fuzzy matching, "X to Y"). Works as a Raycast fallback command. */
export default async function searchToolshed(props: LaunchProps<{ arguments: { query: string } }>) {
  const query = (props.arguments.query ?? props.fallbackText ?? "").trim();
  await open(`toolshed://search?q=${encodeURIComponent(query)}`);
}
