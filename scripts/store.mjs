// Packs the finished Windows app for the Microsoft Store into src-tauri/target/store. Run `npm run tauri build` first.
// The Store signs the package itself. Name and publisher come from Partner Center, under Product identity, through
// STORE_NAME, STORE_PUBLISHER and STORE_PUBLISHER_NAME. Without them the package is only good for tests.
import { execFileSync } from "node:child_process"
import { cpSync, existsSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs"
import { join } from "node:path"

const { STORE_NAME: name, STORE_PUBLISHER: publisher, STORE_PUBLISHER_NAME: publisherName } = process.env
const isReal = Boolean(name && publisher && publisherName)
if (!isReal && (name || publisher || publisherName)) throw new Error("STORE_NAME, STORE_PUBLISHER and STORE_PUBLISHER_NAME go together")

const { version } = JSON.parse(readFileSync("src-tauri/tauri.conf.json", "utf8"))
const [major, minor, patch] = version.split(".").map(Number)
const escaped = (text) => text.replace(/[&<>"]/g, (c) => `&#${c.charCodeAt(0)};`)
const values = {
  name: name || "Entopia.Test",
  publisher: publisher || "CN=Entopia Test",
  publisherName: publisherName || "Entopia Test",
  // The Store takes no version that starts with 0 and keeps the last number for itself
  version: `${major + 1}.${minor}.${patch}.0`,
}

const built = "src-tauri/target/release"
const out = "src-tauri/target/store"
const app = join(out, "app")
if (!existsSync(join(built, "entopia.exe"))) throw new Error("Run npm run tauri build first")
rmSync(out, { recursive: true, force: true })
mkdirSync(app, { recursive: true })

cpSync(join(built, "entopia.exe"), join(app, "entopia.exe"))
// The download of llama.cpp has many tools the app never starts
const isNeeded = (file) => {
  const [tool] = file.match(/llama[^\\/]*[\\/]([^\\/]+)$/)?.slice(1) ?? [""]
  return !(/\.exe$|-impl\.dll$/.test(tool) && !tool.startsWith("llama-server")) && tool !== "ggml-rpc.dll"
}
cpSync("engine", join(app, "engine"), { recursive: true, filter: isNeeded })
cpSync("licenses", join(app, "licenses"), { recursive: true })
cpSync("src-tauri/windows/store/Assets", join(app, "Assets"), { recursive: true })
const manifest = readFileSync("src-tauri/windows/store/AppxManifest.xml", "utf8").replace(/\{(\w+)\}/g, (_, key) => escaped(values[key]))
writeFileSync(join(app, "AppxManifest.xml"), manifest)

const kits = join(process.env["ProgramFiles(x86)"], "Windows Kits", "10", "bin")
const kit = readdirSync(kits).filter((v) => existsSync(join(kits, v, "x64", "makeappx.exe"))).sort().pop()
const run = (tool, ...args) => execFileSync(join(kits, kit, "x64", `${tool}.exe`), args, { stdio: ["ignore", "pipe", "inherit"] })
const config = join(out, "priconfig.xml")
run("makepri", "createconfig", "/cf", config, "/dq", "en-US", "/o")
// Otherwise the big icons go into a second list, which only a bundle of packages reads
writeFileSync(config, readFileSync(config, "utf8").replace(/<packaging>[\s\S]*?<\/packaging>/, ""))
run("makepri", "new", "/pr", app, "/cf", config, "/mn", join(app, "AppxManifest.xml"), "/of", join(app, "resources.pri"), "/o")
const file = join(out, `Entopia_${values.version}_x64.msix`)
run("makeappx", "pack", "/d", app, "/p", file, "/o")
console.log(`${file}${isReal ? "" : ", only for tests"}`)
