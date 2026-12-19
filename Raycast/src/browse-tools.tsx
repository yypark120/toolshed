import { Action, ActionPanel, Color, Icon, List, environment } from "@raycast/api";
import { readFileSync } from "fs";
import { join } from "path";

type Tool = { id: string; name: string; summary: string; category: string; keywords: string[] };
type Category = { id: string; title: string; tools: Tool[] };

const looks: Record<string, { icon: Icon; color: Color }> = {
  video: { icon: Icon.Video, color: Color.Magenta },
  audio: { icon: Icon.Music, color: Color.Orange },
  images: { icon: Icon.Image, color: Color.Purple },
  docs: { icon: Icon.Document, color: Color.Red },
  text: { icon: Icon.Text, color: Color.Blue },
  files: { icon: Icon.Folder, color: Color.Blue },
  mac: { icon: Icon.Desktop, color: Color.SecondaryText },
  developer: { icon: Icon.Terminal, color: Color.Purple },
};

/** Every tool, grouped by category. Raycast filters on name and the catalog's phrases. */
export default function BrowseTools() {
  const categories: Category[] = JSON.parse(readFileSync(join(environment.assetsPath, "tools.json"), "utf8"));
  return (
    <List searchBarPlaceholder="I need to…">
      {categories.map((category) => (
        <List.Section key={category.id} title={category.title}>
          {category.tools.map((tool) => {
            const look = looks[category.id] ?? { icon: Icon.Hammer, color: Color.SecondaryText };
            const url = `toolshed://tool/${tool.id}`;
            return (
              <List.Item
                key={tool.id}
                title={tool.name}
                subtitle={tool.summary}
                keywords={tool.keywords}
                icon={{ source: look.icon, tintColor: look.color }}
                actions={
                  <ActionPanel>
                    <Action.Open title="Open in Toolshed" target={url} />
                    <Action.CopyToClipboard title="Copy Link" content={url} />
                  </ActionPanel>
                }
              />
            );
          })}
        </List.Section>
      ))}
    </List>
  );
}
