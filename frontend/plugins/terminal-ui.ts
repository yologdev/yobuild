// A terminal frontend built from pi's UI library (pi-tui), on the
// `yobuild::frontend` protocol: a program yobuild starts in its terminal
// (`src/frontend/terminal.rs`). It joins the session over the WebSocket the
// page uses too (its address, with its token, handed over on descriptor 3),
// renders what arrives, and sends what the user types. Plugins' questions
// (`uiRequest`) are answered in the editor.
//
// Handed a `demo` prompt, it runs that headless — rendered into memory, the
// screen printed when the run ends — instead of reading the keyboard.
// The keyboard is stdin when it is a terminal, otherwise /dev/tty (macOS /
// Linux). It must stay in the terminal's process group: in a group of its
// own that read would stop it.

import * as fs from 'node:fs'
import * as tty from 'node:tty'
// The answer parsing and the terminal's text cleaning the page's tests
// cover (`node --test frontend/web/lib.test.js`).
import { jsonText, parseAnswer, signInLink, terminalText } from '../web/lib.js'
import {
  Container,
  Editor,
  Markdown,
  ProcessTerminal,
  setCapabilityOverrides,
  Text,
  TuiMainScreen,
  matchesKey,
  type Terminal,
} from '@earendil-works/pi-tui'

/** The session's end of the connection. */
interface Client {
  receive(message: Message): Promise<void>
  /** The connection is gone, however: the screen is given back. */
  closed(): void
}

interface Frontend {
  connect(client: Client): void
  send(message: Record<string, unknown>): Promise<void>
  /** Leave: the session ended, and this program with it. */
  leave(): void
}

type Message = { type: string; [field: string]: any }

const ansi = (code: string) => (text: string) => `\x1b[${code}m${text}\x1b[0m`

// Text from the session, cleaned for the terminal (design §5, "Untrusted
// text in the terminal UI"): every string drawn that did not originate here
// — each `say(…)` argument, the tool line, the answer's `Markdown`, the
// editor's prefill, stderr — goes through it at the call, before this file
// styles it (`say` itself does not clean), so the escapes on screen are this
// file's and pi-tui's only. For display only: answers use the request as
// received.
const t = (value: unknown) => terminalText(value)

// No terminal hyperlinks (OSC 8): pi-tui then prints a link's target after
// its text whenever they differ, so a `javascript:` link is text and a link
// showing one address cannot open another.
setCapabilityOverrides({ hyperlinks: false })
const [dim, bold, cyan, green, red, yellow] = ['2', '1', '36', '32', '31', '33'].map(ansi)

const markdownTheme = {
  heading: bold, link: cyan, linkUrl: dim, code: yellow, codeBlock: (t: string) => t,
  codeBlockBorder: dim, quote: dim, quoteBorder: dim, hr: dim, listBullet: cyan,
  bold, italic: ansi('3'), strikethrough: ansi('9'), underline: ansi('4'),
}
const editorTheme = {
  borderColor: dim,
  selectList: { selectedPrefix: cyan, selectedText: bold, description: dim, scrollInfo: dim, noMatch: dim },
}

/** Renders into memory: the headless `demo` mode. */
class MemoryTerminal implements Terminal {
  start() {}
  stop() {}
  async drainInput() {}
  write() {}
  get columns() { return 100 }
  get rows() { return 40 }
  get kittyProtocolActive() { return false }
  moveBy() {}
  hideCursor() {}
  showCursor() {}
  clearLine() {}
  clearFromCursor() {}
  clearScreen() {}
  setTitle() {}
  setProgress() {}
  setProgramStatus() {}
}

/** The title a tool's view (`details.view = {call?, result?}`) gives its call. */
const viewTitle = (details: any): string | undefined => {
  const title = details?.view?.result?.title ?? details?.view?.call?.title
  return typeof title === 'string' && title ? short(t(title), 60) : undefined
}

const short = (value: unknown, max = 70) => {
  const text = typeof value === 'string' ? value : jsonText(value)
  return text.length > max ? `${text.slice(0, max)}…` : text
}

const ui = {
  start(frontend: Frontend, demo: string | undefined) {
    const headless = demo !== undefined
    let terminal: Terminal
    if (headless) terminal = new MemoryTerminal()
    else {
      if (!process.stdin.isTTY) {
        const keyboard = new tty.ReadStream(fs.openSync('/dev/tty', 'r'))
        Object.defineProperty(process, 'stdin', { value: keyboard, configurable: true })
      }
      terminal = new ProcessTerminal()
    }
    const tui = new TuiMainScreen(terminal)
    const header = new Text(bold('yoagent') + dim(' · terminal frontend · same session a browser can join'), 1, 1)
    const log = new Container()
    const idle = dim('Enter to send · Ctrl+C stops a run, or quits when idle')
    const status = new Text(idle, 1, 0)
    const editor = new Editor(tui, editorTheme)
    for (const c of [header, log, status, editor]) tui.addChild(c)
    tui.setFocus(editor)

    let running = false
    let answer: Markdown | undefined
    let answerText = ''
    const tools = new Map<string, Text>()
    // Plugin questions waiting for an answer, oldest first; the editor
    // answers the first.
    const questions: { id: number; request: Message }[] = []
    const say = (text: string) => log.addChild(new Text(text, 1, 0))
    const send = (message: Record<string, unknown>) =>
      frontend.send(message).catch((e: unknown) => {
        say(red(`could not send: ${short(t(String(e)))}`))
        tui.requestRender()
      })
    // The screen is gone by then: a failed quit is told on stderr.
    const quit = () => {
      tui.stop()
      frontend
        .send({ type: 'quit' })
        .catch((e: unknown) => process.stderr.write(`yoagent: could not quit the session: ${t(String(e))}\n`))
    }
    // Text an `input` question put in the editor, cleared if the question
    // closes before the user answers.
    let prefilled: string | undefined

    const showQuestion = () => {
      const first = questions[0]
      if (!first) {
        status.setText(running ? yellow('working…') : idle)
        return
      }
      const r = first.request
      say(bold(`  ? ${t(r.title)}`) + (r.message ? dim(` — ${t(r.message)}`) : ''))
      if (r.kind === 'select') r.options.forEach((o: string, i: number) => say(`    ${i + 1}. ${t(o)}`))
      // A sign-in: its host, then its link on a line of its own (a short
      // one, yobuild's, that sends the browser on); none shown otherwise.
      if (r.kind === 'signIn') {
        say(`    the sign-in page is at ${t(r.host)}`)
        const shown = signInLink(r)
        say(
          shown.link
            ? `    ${t(shown.link)}`
            : shown.printed
              ? dim('    open the link yobuild printed, on the machine it runs on')
              : red('    its link cannot be shown here (neither https nor yobuild\'s own): type cancel'),
        )
      }
      // Shown cleaned: an answer typed from it is the cleaned text.
      if (r.kind === 'input' && r.value) {
        prefilled = t(r.value)
        editor.setText(prefilled)
      }
      status.setText(
        yellow(
          r.kind === 'confirm'
            ? 'answer y or n'
            : r.kind === 'select'
              ? r.multiple
                ? 'answer with numbers, e.g. 1,3 (empty for none)'
                : 'answer with a number (empty for no choice)'
              : r.kind === 'signIn'
                ? 'sign in in your browser (type cancel to give it up)'
                : 'type your answer',
        ),
      )
    }
    const askUser = (id: number, r: Message) => {
      if (r.kind === 'notify') return say(yellow(`  ! ${t(r.message)}`))
      if (headless) {
        say(bold(`  ? ${t(r.title)}`) + (r.message ? dim(` — ${t(r.message)}`) : ''))
        // A sign-in is left to time out, as nobody there would: a cancel
        // would be a user's choice.
        if (r.kind === 'signIn') return say(dim('  left unanswered (headless demo)'))
        // Nobody to ask: decline.
        const value = r.kind === 'confirm' ? false : null
        say(dim(`  answered: ${jsonText(value)} (headless demo)`))
        send({ type: 'uiResponse', id, value })
        return
      }
      if (questions.some((q) => q.id === id)) return
      questions.push({ id, request: r })
      if (questions.length === 1) showQuestion()
    }

    const answerQuestion = (text: string) => {
      const first = questions[0]
      if (!first) return false
      const { id, request } = first
      const parsed = parseAnswer(request, text)
      if ('error' in parsed) {
        // Not an answer: ask again rather than guess, the text kept to edit.
        say(red(`  ${t(parsed.error)}`))
        editor.setText(text)
        return true
      }
      const { value } = parsed
      say(dim(`  answered: ${t(jsonText(value))}`))
      prefilled = undefined
      questions.shift()
      send({ type: 'uiResponse', id, value })
      showQuestion()
      return true
    }

    editor.onSubmit = (text) => {
      editor.setText('')
      if (answerQuestion(text)) return tui.requestRender()
      if (!text.trim()) return
      // While a run is in progress the session queues it.
      send({ type: 'prompt', text })
    }
    tui.addInputListener((data) => {
      if (!matchesKey(data, 'ctrl+c') && !matchesKey(data, 'ctrl+d')) return undefined
      if (running && matchesKey(data, 'ctrl+c')) send({ type: 'abort' })
      else quit()
      return { consume: true }
    })

    const onEvent = (e: Message) => {
      switch (e.type) {
        case 'messageUpdate':
          if (e.delta?.type !== 'text') return
          if (!answer) {
            answerText = ''
            answer = new Markdown('', 1, 0, markdownTheme)
            log.addChild(answer)
          }
          // The whole answer so far, cleaned each time.
          answerText += e.delta.delta
          answer.setText(t(answerText))
          return
        case 'messageEnd':
          answer = undefined
          return
        case 'toolExecutionStart': {
          const line = new Text(yellow('  ▶ ') + `${t(e.toolName)} ${dim(t(short(e.args)))}`, 1, 0)
          tools.set(e.toolCallId, line)
          log.addChild(line)
          return
        }
        case 'toolExecutionEnd':
          // A tool's view (`details.view`) names the call better than its tool name.
          tools
            .get(e.toolCallId)
            ?.setText(`${e.isError ? red('  ▶ ') : green('  ▶ ')}${viewTitle(e.result?.details) ?? t(e.toolName)} ${e.isError ? red('✗') : green('✓')}`)
          tools.delete(e.toolCallId)
          return
        case 'providerRetry':
          say(dim('  (retrying the model request)'))
      }
    }

    const outcomeLine = (m: Message) => {
      switch (m.outcome) {
        case 'completed':
          return undefined
        case 'aborted':
          return yellow('  stopped')
        case 'rejected':
          return red(`  refused: ${t(m.error ?? 'input rejected')}`)
        case 'stopped':
          return yellow(`  stopped early: ${t(m.error ?? 'a limit')}`)
        default:
          return red(`  failed: ${t(m.error ?? 'unknown error')}`)
      }
    }

    const handle = (message: Message) => {
      switch (message.type) {
        case 'runStart':
          running = true
          say(cyan('› ') + t(message.prompt))
          status.setText(yellow('working…') + dim(' Ctrl+C to stop'))
          break
        case 'event':
          onEvent(message.event)
          break
        case 'runEnd': {
          running = false
          answer = undefined
          const line = outcomeLine(message)
          if (line) say(line)
          status.setText(idle)
          if (headless) {
            const lines = [header, log, status].flatMap((c) => c.render(100))
            process.stdout.write(`${lines.map((l) => l.trimEnd()).join('\n')}\n`)
            quit()
          }
          break
        }
        case 'notice':
          say(message.level === 'error' ? red(`  ! ${t(message.message)}`) : yellow(`  ! ${t(message.message)}`))
          break
        case 'hello':
          for (const { id, request } of message.uiRequests ?? []) askUser(id, request)
          break
        case 'uiRequest':
          askUser(message.id, message.request)
          break
        case 'uiResolved': {
          const index = questions.findIndex((q) => q.id === message.id)
          if (index >= 0) {
            questions.splice(index, 1)
            const why: Record<string, string> = {
              answered: 'answered elsewhere',
              timedOut: 'timed out: the safe answer was used',
              withdrawn: 'withdrawn',
            }
            say(dim(`  (${why[message.reason] ?? 'closed'})`))
            if (index === 0) {
              if (prefilled !== undefined && editor.getText() === prefilled) editor.setText('')
              prefilled = undefined
              showQuestion()
            }
          }
          break
        }
        case 'closed':
          tui.stop()
          if (!headless) process.stderr.write('yoagent: the session ended\n')
          frontend.leave()
      }
    }

    // A message this frontend fails on is shown, not thrown: a throw would
    // disconnect it from the session.
    const receive = async (message: Message) => {
      try {
        handle(message)
      } catch (e) {
        say(red(`  (could not show a ${short(t(String(message?.type)), 20)} message: ${short(t(String(e)))})`))
      }
      tui.requestRender()
    }

    frontend.connect({ receive, closed: () => tui.stop() })
    tui.start()
    if (headless) send({ type: 'prompt', text: demo! })
  },
}

// The session: one WebSocket, the protocol's messages as JSON text.
// yobuild hands the address over on a pipe of this program's own (fd 3,
// `{url, demo}`), not in the environment, which other processes can read:
// whoever has it answers the session's questions. (Off unix, the
// environment.)
const handed = ((): { url?: string; demo?: string | null } => {
  if (process.platform === 'win32') return { url: process.env.YOBUILD_UI_URL, demo: process.env.YOBUILD_UI_DEMO }
  try {
    const start = JSON.parse(fs.readFileSync(3, 'utf8'))
    fs.closeSync(3)
    return start
  } catch {
    return {}
  }
})()
const url = handed.url
if (!url) {
  process.stderr.write('yobuild starts the terminal UI itself (`yobuild run` on a manifest with `terminal = true`)\n')
  process.exit(2)
}
const socket = new WebSocket(url)
let client: Client | undefined
// Left on the session's word: any other end is yobuild gone.
let left = false
const opened = new Promise<void>((resolve, reject) => {
  socket.addEventListener('open', () => resolve())
  socket.addEventListener('error', () => reject(new Error('the session could not be reached')))
})
// Its failure is said by whoever sends, or by the socket's close.
opened.catch(() => {})
// One message at a time, in the order they came.
let handled: Promise<void> = Promise.resolve()
socket.addEventListener('message', (event) => {
  let message: Message
  try {
    message = JSON.parse(String(event.data))
  } catch {
    return
  }
  handled = handled.then(() => client?.receive(message))
})
socket.addEventListener('close', () => {
  void handled.then(() => {
    client?.closed()
    if (!left) process.stderr.write('yobuild: the terminal UI lost the session\n')
    process.exit(left ? 0 : 1)
  })
})
ui.start(
  {
    connect(joining) {
      client = joining
    },
    async send(message) {
      await opened
      if (socket.readyState !== WebSocket.OPEN) throw new Error('the session is gone')
      socket.send(JSON.stringify(message))
    },
    leave() {
      left = true
      socket.close()
    },
  },
  handed.demo ?? undefined,
)
// Told to leave (yobuild stopping it), or failing: the terminal restored
// first — pi-tui holds it raw.
const restore = () => {
  try {
    client?.closed()
  } catch {
    // Nothing more to restore it with.
  }
}
// (SIGINT and SIGQUIT too: sent to the process group, not typed — the
// terminal is raw — they would end Node with the terminal as it is.)
const SIGNALS = { SIGTERM: 143, SIGHUP: 129, SIGINT: 130, SIGQUIT: 131 } as const
for (const signal of Object.keys(SIGNALS) as (keyof typeof SIGNALS)[]) {
  process.on(signal, () => {
    restore()
    process.exit(SIGNALS[signal])
  })
}
for (const failure of ['uncaughtException', 'unhandledRejection'] as const) {
  process.on(failure, (error) => {
    restore()
    process.stderr.write(`yobuild: the terminal UI failed: ${error instanceof Error ? (error.stack ?? error.message) : String(error)}\n`)
    process.exit(1)
  })
}
