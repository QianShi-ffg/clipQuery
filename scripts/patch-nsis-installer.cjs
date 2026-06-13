const fs = require("node:fs");
const path = require("node:path");
const { execFileSync } = require("node:child_process");

const root = path.resolve(__dirname, "..");
const pkg = JSON.parse(fs.readFileSync(path.join(root, "package.json"), "utf8"));
const nsisDir = path.join(root, "src-tauri", "target", "release", "nsis", "x64");
const scriptPath = path.join(nsisDir, "installer.nsi");
const makensis = path.join(root, "src-tauri", "target", ".tauri", "NSIS", "makensis.exe");
const setupPath = path.join(
  root,
  "src-tauri",
  "target",
  "release",
  "bundle",
  "nsis",
  `ClipQuery_Setup_${pkg.version}.exe`,
);
const rawSetupPath = path.join(
  root,
  "src-tauri",
  "target",
  "release",
  "bundle",
  "nsis",
  `ClipQuery_${pkg.version}_x64-setup.exe`,
);
const outputPath = path.join(nsisDir, "nsis-output.exe");

if (!fs.existsSync(scriptPath)) {
  throw new Error(`NSIS script not found: ${scriptPath}`);
}

if (!fs.existsSync(makensis)) {
  throw new Error(`makensis.exe not found: ${makensis}`);
}

let script = fs.readFileSync(scriptPath, "utf8");
const reinstallPage = "Page custom PageReinstall PageLeaveReinstall";
const disabledReinstallPage = "; ClipQuery disables Tauri's maintenance page here. Setup is install/reinstall only.\r\n; Page custom PageReinstall PageLeaveReinstall";

if (!script.includes("ClipQuery disables Tauri's maintenance page here")) {
  if (!script.includes(reinstallPage)) {
    throw new Error("Unable to find the Tauri reinstall page registration.");
  }
  script = script.replace(reinstallPage, disabledReinstallPage);
  fs.writeFileSync(scriptPath, script, "utf8");
}

const activeReinstallPage = fs
  .readFileSync(scriptPath, "utf8")
  .split(/\r?\n/)
  .some((line) => line.trim() === reinstallPage);

if (activeReinstallPage) {
  throw new Error("Tauri reinstall page is still actively registered after patching.");
}

execFileSync(makensis, ["installer.nsi"], {
  cwd: nsisDir,
  stdio: "inherit",
});

if (!fs.existsSync(outputPath)) {
  throw new Error(`Patched NSIS output was not generated: ${outputPath}`);
}

fs.mkdirSync(path.dirname(setupPath), { recursive: true });
fs.copyFileSync(outputPath, setupPath);
fs.unlinkSync(outputPath);
if (fs.existsSync(rawSetupPath)) {
  fs.unlinkSync(rawSetupPath);
}
console.log(`Patched installer written to ${setupPath}`);
