// Copies the signed Windows program into bin/ for the win32-x64 package.
//   node scripts/stage-exe.mjs <path-to-windows-toolbox.exe>
import { copyFileSync, mkdirSync, statSync, writeFileSync, readFileSync } from "node:fs";
import { createHash } from "node:crypto";

const src = process.argv[2];
if (!src) {
  console.error("usage: node scripts/stage-exe.mjs <windows-toolbox.exe>");
  process.exit(2);
}
const bytes = readFileSync(src);
if (bytes.length < 1_000_000 || bytes[0] !== 0x4d || bytes[1] !== 0x5a) {
  console.error("that does not look like a Windows program (no MZ header, or too small)");
  process.exit(1);
}
mkdirSync("bin", { recursive: true });
copyFileSync(src, "bin/process-manager.exe");
const sha = createHash("sha256").update(bytes).digest("hex");
writeFileSync("bin/process-manager.exe.sha256", sha + "  process-manager.exe\n");
console.log("staged bin/process-manager.exe", statSync("bin/process-manager.exe").size, "bytes, sha256", sha);
