// Builds the .vsix with vsce and checks what went into it.
//   node scripts/package.mjs [--target win32-x64] [--out <folder>]
// With --target win32-x64 the staged bin/process-manager.exe must exist (npm run stage:exe).
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, statSync } from "node:fs";
import { createHash } from "node:crypto";
import { join } from "node:path";

const arg = (name) => {
  const i = process.argv.indexOf(name);
  return i >= 0 ? process.argv[i + 1] : undefined;
};
const target = arg("--target");
const outDir = arg("--out") ?? ".";
const pkg = JSON.parse(readFileSync("package.json", "utf8"));
mkdirSync(outDir, { recursive: true });
if (target === "win32-x64" && !existsSync("bin/process-manager.exe")) {
  console.error("bin/process-manager.exe is missing: run  npm run stage:exe -- <windows-toolbox.exe>  first");
  process.exit(1);
}
if (target !== "win32-x64" && existsSync("bin/process-manager.exe")) {
  console.error("bin/process-manager.exe exists but this is not a win32-x64 package; remove bin/ for the universal package");
  process.exit(1);
}
const file = join(outDir, `process-manager-${pkg.version}${target ? "-" + target : ""}.vsix`);
// README and CHANGELOG images are relative (media/...). The Marketplace needs https addresses, so they are rewritten to raw.githubusercontent.com.
const RAW = "https://raw.githubusercontent.com/KrishnaDistributedcomputing/local-ai-pc-manager/main/vscode-extension/";
const BLOB = "https://github.com/KrishnaDistributedcomputing/local-ai-pc-manager/blob/main/vscode-extension/";
for (const f of ["README.md", "CHANGELOG.md"]) {
  const text = readFileSync(f, "utf8");
  const images = [...text.matchAll(/!\[[^\]]*\]\(([^)\s]+)/g)].map((m) => m[1]);
  const badImg = images.filter((u) => /\.svg($|\?)/i.test(u) || /^http:/i.test(u));
  if (badImg.length) {
    console.error("the Marketplace refuses SVG and http images in " + f + ":", badImg);
    process.exit(1);
  }
  for (const u of images.filter((u) => !/^https:/i.test(u))) {
    if (!existsSync(u)) {
      console.error(f + " refers to an image that does not exist: " + u);
      process.exit(1);
    }
  }
}
for (const key of ["publisher", "license", "icon", "repository", "bugs", "homepage", "categories", "keywords"]) {
  if (!pkg[key] || (Array.isArray(pkg[key]) && pkg[key].length === 0)) {
    console.error("package.json is missing " + key + " (the Marketplace wants it)");
    process.exit(1);
  }
}
if (pkg.keywords.length > 30) {
  console.error("more than 30 keywords");
  process.exit(1);
}
if (!/\.png$/i.test(pkg.icon)) {
  console.error("the Marketplace icon must be a PNG");
  process.exit(1);
}
const args = ["vsce", "package", "--no-dependencies", "--baseImagesUrl", RAW, "--baseContentUrl", BLOB, "--out", file];
if (target) args.push("--target", target);
execFileSync("npx", args, { stdio: "inherit", shell: process.platform === "win32" });

// Verify: list the files and refuse anything that looks like a secret or a stray build artifact.
const list = execFileSync("npx", ["vsce", "ls", "--no-dependencies"], { encoding: "utf8", shell: process.platform === "win32" })
  .split(/\r?\n/).map((s) => s.trim()).filter(Boolean);
const bad = list.filter((f) => /\.(key|pem|pfx|p12|env|crt|cer|map|ts)$/i.test(f) || /(^|\/)\.(git|env)/.test(f) || /node_modules|codesign|secret|token/i.test(f));
if (bad.length) {
  console.error("refusing: suspicious files in the package:", bad);
  process.exit(1);
}
console.log("package contents:\n  " + list.join("\n  "));
console.log(file, statSync(file).size, "bytes, sha256", createHash("sha256").update(readFileSync(file)).digest("hex"));
