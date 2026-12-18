#!/usr/bin/env node

// set-version.cjs — установка версии релиза перед сборкой (роадмап 09, этап 1).
//
// Вызывается из .github/workflows/build.yml с версией из тега
// MAJOR.MINOR.PATCH. Обновляет все файлы, определяющие версию приложения:
//
//   package.json           — npm-метаданные проекта
//   src-tauri/tauri.conf.json — версия бандла и имя NSIS-инсталлятора
//   src-tauri/Cargo.toml   — версия крейта soundhotkeys
//   Cargo.toml             — [workspace.package].version, которую наследуют ms-*
//
// Фронтенд читает версию через транспорт (getVersion), поэтому
// src/version.ts из app-tts-v2 здесь не нужен.

const fs = require('fs');
const path = require('path');

const version = process.argv[2];

if (!version) {
  console.error('Usage: node set-version.cjs <version>');
  process.exit(1);
}

if (!/^\d+\.\d+\.\d+$/.test(version)) {
  console.error(`set-version: "${version}" is not a MAJOR.MINOR.PATCH version`);
  process.exit(1);
}

// The committed JSON files use a compact style (inline arrays), so patch the
// first "version" key in place instead of re-serializing the whole file. In
// both files the top-level key comes before any nested objects that could
// introduce another "version" key.
function patchJsonVersion(filePath, version) {
  const text = fs.readFileSync(filePath, 'utf8');
  if (!/"version"\s*:\s*"[^"]*"/.test(text)) {
    console.error(`set-version: no "version" key found in ${filePath}`);
    process.exit(1);
  }
  fs.writeFileSync(filePath, text.replace(/"version"\s*:\s*"[^"]*"/, `"version": "${version}"`));
  console.log(`  ${path.relative(process.cwd(), filePath)}: ${version}`);
}

console.log(`Setting version: ${version}`);

patchJsonVersion(path.join(__dirname, '..', 'package.json'), version);
patchJsonVersion(path.join(__dirname, '..', 'src-tauri', 'tauri.conf.json'), version);

// Update Cargo.toml files. The line-anchored replace touches only the package
// version: dependency versions are nested inside inline tables, never at the
// start of a line.
for (const rel of ['src-tauri/Cargo.toml', 'Cargo.toml']) {
  const cargoPath = path.join(__dirname, '..', rel);
  let cargoContent = fs.readFileSync(cargoPath, 'utf8');
  cargoContent = cargoContent.replace(/^version = ".*"$/m, `version = "${version}"`);
  fs.writeFileSync(cargoPath, cargoContent);
  console.log(`  ${rel}: ${version}`);
}
