// Gets the font of the headlines, for the app and the page. Its licence allows both, but not a copy in a public
// repository, so it is downloaded and checked against a known SHA-256.
import { createHash } from "node:crypto"
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs"
import { dirname, join } from "node:path"
import { fileURLToPath } from "node:url"

const FONT = "https://cdn.fontshare.com/wf/B6GES4QEPQGIH3SIMVROZEJB5KYRDOOZ/I2VUBXIRIDGSQRZKEUK2BCQFVFGY23IU/GYEHMKM4WLQ6PSICX7BGETP2NBT6NI6Z.woff2"
const SHA = "f657d3d78413a405cf2a468d30c1cb09cb487103904b14b52e6103bc7dc85b3c"

const root = join(dirname(fileURLToPath(import.meta.url)), "..")
const places = ["src/fonts", "site/fonts"].map((folder) => join(root, folder, "bespoke-serif.woff2"))
const isRight = (data) => createHash("sha256").update(data).digest("hex") === SHA

const missing = places.filter((place) => !existsSync(place) || !isRight(readFileSync(place)))
if (missing.length) {
  const answer = await fetch(FONT)
  if (!answer.ok) throw new Error(`The headline font failed with HTTP ${answer.status}`)
  const data = Buffer.from(await answer.arrayBuffer())
  if (!isRight(data)) throw new Error("The headline font has the wrong checksum")
  for (const place of missing) {
    mkdirSync(dirname(place), { recursive: true })
    writeFileSync(place, data)
  }
}
console.log("The headline font is there")
