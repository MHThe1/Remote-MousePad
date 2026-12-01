import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, existsSync } from "node:fs";
import { fileURLToPath } from "node:url";

const publicDir = fileURLToPath(new URL("../public/", import.meta.url));
const indexHtml = readFileSync(fileURLToPath(new URL("../index.html", import.meta.url)), "utf8");
const manifest = JSON.parse(readFileSync(publicDir + "manifest.json", "utf8")) as {
  icons: { src: string; sizes: string; type: string; purpose?: string }[];
};

/** Width, height and PNG colour type (2 = RGB, 6 = RGBA) from the IHDR chunk. */
function pngInfo(file: string) {
  const buf = readFileSync(file);
  assert.equal(buf.toString("ascii", 1, 4), "PNG", `${file} is not a PNG`);
  return { width: buf.readUInt32BE(16), height: buf.readUInt32BE(20), colorType: buf[25] };
}

const publicFile = (href: string) => publicDir + href.replace(/^\//, "");

function linkHref(rel: string): string | undefined {
  const tag = indexHtml.match(new RegExp(`<link[^>]*rel="${rel}"[^>]*>`))?.[0];
  return tag?.match(/href="([^"]+)"/)?.[1];
}

test("every manifest icon exists at the size it declares", () => {
  assert.ok(manifest.icons.length > 0);
  for (const icon of manifest.icons) {
    const file = publicFile(icon.src);
    assert.ok(existsSync(file), `missing ${icon.src}`);
    const [w, h] = icon.sizes.split("x").map(Number);
    const info = pngInfo(file);
    assert.deepEqual([info.width, info.height], [w, h], `${icon.src} size`);
  }
});

test("manifest has 192px and 512px icons and a maskable icon for Android", () => {
  const sizes = manifest.icons.map((i) => i.sizes);
  assert.ok(sizes.includes("192x192"));
  assert.ok(sizes.includes("512x512"));
  assert.ok(manifest.icons.some((i) => i.purpose?.split(" ").includes("maskable")));
});

test("iPhone home screen icon is a 180px opaque PNG", () => {
  const href = linkHref("apple-touch-icon");
  assert.ok(href, "index.html needs <link rel=\"apple-touch-icon\">");
  const file = publicFile(href);
  assert.ok(existsSync(file), `missing ${href}`);
  const info = pngInfo(file);
  assert.deepEqual([info.width, info.height], [180, 180]);
  // iOS paints transparent pixels black, so the icon must have no alpha channel.
  assert.equal(info.colorType, 2, "apple-touch-icon must be RGB without alpha");
});

test("browser tab icon is linked and exists", () => {
  const href = linkHref("icon");
  assert.ok(href, "index.html needs <link rel=\"icon\">");
  assert.ok(existsSync(publicFile(href)), `missing ${href}`);
});
