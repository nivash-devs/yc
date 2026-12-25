// Writes update.json, which installed apps read to find the newest version. Args: the folder with both files, the version
import { createHash } from "node:crypto"
import { readFileSync, writeFileSync } from "node:fs"
import { join } from "node:path"

const [folder, version] = process.argv.slice(2)
const { version: built } = JSON.parse(readFileSync("src-tauri/tauri.conf.json", "utf8"))
// Otherwise the installed app would think there is always something newer
if (version !== built) throw new Error(`The tag says ${version}, but the app is ${built}`)

const about = (file) => {
  const bytes = readFileSync(join(folder, file))
  return { file, size: bytes.length, sha256: createHash("sha256").update(bytes).digest("hex") }
}
const list = { version, windows: about("Ardent-Windows.exe"), mac: about("Ardent-Mac.dmg") }
writeFileSync(join(folder, "update.json"), JSON.stringify(list, null, 2))
console.log(list)
