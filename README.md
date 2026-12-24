# Local Search

Ask your files a question and get the answer with the exact page it came from. Everything runs on your own computer, so nothing is uploaded and it works without internet.

## What it does

- Reads PDFs, scans, photos, screenshots, Word, PowerPoint, Excel, CSV and text files
- Finds passages by words and by meaning, then a local AI writes a short answer with its sources
- Shows the real page next to the answer so you can check it
- Notices new, changed and deleted files by itself
- `Ctrl Shift Space` brings it up from anywhere, `Cmd Shift Space` on a Mac

## Run it

You need [Node](https://nodejs.org) and [Rust](https://rustup.rs). Windows also needs the Microsoft C++ Build Tools, a Mac needs the Xcode command line tools.

```
npm install
npm start
```

The first start asks to download the AI models, about 5 GB. After that it works offline.

It runs on 64-bit Windows 10 or 11 and on Macs with Apple silicon. 16 GB of memory is recommended.

## Build an installer

```
npm run setup
npm run tauri build
```

The installers are not signed with a paid certificate yet. Windows shows a warning on the first start, choose More info and then Run anyway. On a Mac, open it once, then allow it in System Settings under Privacy & Security.

## Test it

```
cd src-tauri
cargo test
cargo run --release --example check -- ../testdata
```

The first command tests file reading and the index. The second one asks the questions in `testdata/questions.json` and scores the answers. Point it at your own folder with a `files` folder and a `questions.json` to test on your own documents. Everything in `testdata` is made up.

## How it works

| Part | Where |
|---|---|
| Reading and splitting files | `src-tauri/src/extract.rs`, `ocr.rs` |
| Index | `src-tauri/src/db.rs`, SQLite with FTS5 and embeddings |
| Keeping the index fresh | `src-tauri/src/core.rs` |
| Search and prompt | `src-tauri/src/search.rs` |
| Running the models | `src-tauri/src/engine.rs`, llama.cpp |
| Screen | `src` |

Licences of the bundled parts are in `licenses` and in the `engine` folder that setup creates.

The models are Gemma 4 E4B for answers and Qwen3 Embedding 0.6B for search by meaning.
