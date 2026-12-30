# Microsoft Store listing

What goes into Partner Center for each release. The pictures are in `screenshots`, and everything in them is made up.

## Name

Entopia

## Category

Productivity

## Short description

A private AI assistant that has read your files and chats, answers your questions and writes your replies. The AI can run on your own computer.

## Description

Entopia needs a one-time download of about 5.3 GB for its own AI, and 16 GB of memory is recommended. It uses live generative AI, so answers and drafts can be wrong. Check them before you use them.

Entopia finds and reads your files by itself, and the chats you pick. You can leave out any folder. Then you can ask about them or have a reply written, with the right facts already in it. You choose who sees them. Entopia's own AI runs on your computer, so your files are not uploaded, and after the download it works without internet. Or you connect an AI you already use, like ChatGPT or Gemini, and it gets the parts of your files and chats it needs. That can cost money at its maker.

ASK YOUR FILES
Ask when the lease ends or what an invoice came to. You get the answer with its source, and one click shows the page it came from. It reads PDFs, scans, photos, Word, Excel, PowerPoint and text files.

LET IT WRITE THE REPLY
Click into a reply box and tap the left Alt key. Entopia reads the message on your screen, looks into your files and writes the answer there. Hold the right Alt key to say what you want instead.

SEE WHO IS WAITING
Press a button and it reads your chats from the app that is open on your computer. It then shows who is waiting for you, with an answer ready to check. It leaves unread chats alone unless you pick them.

YOU PRESS SEND
Entopia never sends a message by itself.

YOUR DATA STAYS YOURS
There is no account and there are no ads. It counts how often it is used, without your name, files or questions, and you can switch that off. What it saves is encrypted on your computer. You can delete one chat, one app or everything.

If an answer is wrong or harmful, press Report under it.

Entopia is not connected to the makers of the apps it reads from. It works best in English.

## Features

- Answers questions about your files and shows the source
- Writes replies and mails with facts from your files
- Shows who is waiting for an answer
- Listens while you hold the right Alt key, and your voice stays on your computer
- Works without internet with its own AI, after one download
- Never sends anything by itself

## Search terms

Seven at most, without names of other products.

1. private assistant
2. offline ai
3. local ai
4. ask my files
5. write replies
6. document search
7. email drafts

## Links

- Privacy: https://nivash-devs.github.io/yc/privacy.html
- Website: https://nivash-devs.github.io/yc/
- Support: https://nivash-devs.github.io/yc/report.html

## Pictures

1. `1-waiting.png` See who is waiting, with the answer ready
2. `2-answer.png` Ask your files and check the source
3. `3-chats.png` Catch up on every chat at once
4. `4-read.png` You choose which apps it reads
5. `5-magic.png` One key writes the reply where you type

## System requirements

- Windows 10 version 2004 or newer, 64-bit
- 16 GB of memory recommended
- 6 GB of free space
- Microphone only for talking to it

## Product declarations

- Uses live generative AI. Yes
- Accesses personal information. Yes, the privacy link is above
- Depends on software from others. Yes, Microsoft Edge WebView2, which Windows 11 already has

## Why it needs runFullTrust

Entopia is a desktop program written in Rust. It needs full trust to run its AI engine as a second program on the same computer, to read the files of the user so it can answer from them, to read the text of a window through Windows UI Automation when the user presses one of its keys or a Read button, and to write the reply into the box the cursor is in.

## Notes for the testers

- No account or sign-in is needed.
- On the first start press Start, then Next. The AI downloads by itself, about 5.3 GB. The app opens when it is there.
- To try it without any files, type "Write a short mail to Tara that the meeting moves to Friday".
- To try it with files, put a few PDFs into Documents. It finds and reads them by itself after you press Start. Then ask about something in them.
- To try the reply key, open Shortcuts on the left, click into the box in the example and tap the left Alt key.
- Every answer has a Report button. It opens our report page.
- The first answer takes longer, because the AI has to be loaded.
