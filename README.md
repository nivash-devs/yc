# Local Search

[Download for Windows or Mac](https://nivash-devs.github.io/yc/)

A private assistant that has read your files. Ask it anything about them, or let it draft your replies and mails. Everything runs on your own computer, so nothing is uploaded and it works without internet.

## What it does

- Reads PDFs, scans, photos, screenshots, Word, PowerPoint, Excel, CSV, web pages, saved mails, exported WhatsApp chats and text files
- Keeps real conversations, so you can say "make it shorter" or "and what about March"
- Answers with its sources and shows the real page, so you can check it
- Shows your pictures right in the chat. It finds them by the text in them, their name, folder or date
- Magic Reply on Windows. Click into the reply box in WhatsApp, Gmail or another app and tap the right Ctrl twice. It reads the message on the screen and writes the reply right there, with the facts from your files
- Listens on Windows. Hold the right Ctrl anywhere and say as many things as you want in one sentence, like "open Chrome, any meetings on WhatsApp today, and when does the lease end". It does them in order. Or just "open Chrome", "summarize my recent WhatsApp messages", "tell me my recent emails" or "tell her yes, but only after 8". It shows the answer in a small drawer, your chats as cards with their pictures, and opens any app, website, folder or file you name, also "on my second monitor". Your voice never leaves the computer
- Drafts replies, mails and posts with the right details from your files, in your own style
- Gets to know you. It writes notes about your people, projects and plans while the computer is plugged in and you are away. You can read, change and delete all of it
- Reads your WhatsApp, Discord, Instagram and other chats through [Beeper](https://www.beeper.com), if you connect it. It can only read them
- Knows what is in your folders, videos and other files it cannot read included
- Shows who is waiting for your answer and drafts the reply with one click, if your chats are connected
- Notices new, changed and deleted files by itself

| Shortcut | Windows | Mac |
|---|---|---|
| Open it from anywhere | `Ctrl Shift Space` | `Cmd Shift Space` |
| Write a reply where the cursor is | right `Ctrl` twice | not yet |
| Open the drawer to say what to write, sum up a page or fix your text | right `Ctrl` once | not yet |
| Talk to it | hold right `Ctrl` | not yet |
| Draft a reply to the message you copied | `Ctrl Alt R` | `Cmd Option R` |

It never sends anything by itself.

## Run it

You need [Node](https://nodejs.org) and [Rust](https://rustup.rs). Windows also needs the Microsoft C++ Build Tools, a Mac needs the Xcode command line tools.

```
npm install
npm start
```

The first start asks to download the AI models, about 3.5 GB. After that it works offline.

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
| Search | `src-tauri/src/search.rs` |
| Conversations and drafting | `src-tauri/src/chat.rs` |
| Magic Reply | `src-tauri/src/magic` |
| Chats from Beeper, read only | `src-tauri/src/beeper.rs` |
| Notes about the user | `src-tauri/src/memory.rs` |
| Questions about folders | `src-tauri/src/library.rs` |
| Running the models | `src-tauri/src/engine.rs`, llama.cpp |
| Screen | `src` |

Licences of the bundled parts are in `licenses` and in the `engine` folder that setup creates.

Gemma 4 E2B writes, with a small helper model that guesses its next words so it answers faster. Under Speed you can switch to Gemma 4 E4B, which writes a little better and needs a stronger computer. Qwen3 Embedding 0.6B does the search by meaning. Parakeet TDT 0.6B v3 by NVIDIA (CC BY 4.0) writes down what you say, run by whisper.cpp. It is only downloaded once you want to talk.
