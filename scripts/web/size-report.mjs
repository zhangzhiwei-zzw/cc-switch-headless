import { readdirSync, statSync, existsSync } from "node:fs";
import { join } from "node:path";

const root = "dist-web/assets";
const assets = readdirSync(root)
  .filter((name) => /\.(css|js)$/.test(name))
  .map((name) => {
    const file = join(root, name);
    const raw = statSync(file).size;
    const transfer = existsSync(file + ".gz")
      ? statSync(file + ".gz").size
      : raw;
    return { name, raw, transfer };
  })
  .sort((a, b) => b.transfer - a.transfer);
if (!assets.length) throw new Error("Missing Web build");
const kib = (bytes) => (bytes / 1024).toFixed(1);
console.log(
  "### Web assets (KiB)\n\nAll JS and CSS chunks including lazy routes. Transfer uses gzip sidecars when available.\n",
);
console.log("| Chunk | Raw | Transfer |\n| --- | ---: | ---: |");
for (const asset of assets.slice(0, 10))
  console.log(
    "| %s | %s | %s |",
    asset.name,
    kib(asset.raw),
    kib(asset.transfer),
  );
console.log(
  "| All %d chunks | %s | %s |",
  assets.length,
  kib(assets.reduce((n, a) => n + a.raw, 0)),
  kib(assets.reduce((n, a) => n + a.transfer, 0)),
);
