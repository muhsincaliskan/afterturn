import { useState } from 'react'

const agents = [{ name: 'Claude', command: 'claude' }, { name: 'Codex', command: 'codex' }, { name: 'Copilot', command: 'copilot' }]
const plainPath = /^[\w@%+=:,./\\-]+$/
const windows = /^[a-z]:\\/i

function startCommand(checkout: string, command: string) {
  if (windows.test(checkout)) return `cd '${checkout.replaceAll("'", "''")}'; ${command}`
  return `cd ${plainPath.test(checkout) ? checkout : `'${checkout.replaceAll("'", `'\\''`)}'`} && ${command}`
}

// A session hook hands the next step to whichever agent starts here.
export function ContinueWith({ checkout, last }: { checkout?: string; last: string }) {
  const [said, setSaid] = useState<{ command: string; copied: boolean }>()
  if (!checkout) return null
  const next = last.toLowerCase().includes('claude') ? 'Codex' : 'Claude'
  async function copy(agent: string) {
    const command = startCommand(checkout!, agent)
    let copied = true
    try { await navigator.clipboard.writeText(command) } catch { copied = false }
    setSaid({ command, copied })
  }
  return <div className="continue">
    <span id="continue-label">Continue with</span>
    <div role="group" aria-labelledby="continue-label">
      {agents.map(({ name, command }) => <button key={name} type="button" className={name === next ? 'action-primary' : 'action-secondary'} onClick={() => void copy(command)}>{name}</button>)}
    </div>
    <p role="status">{said && <>{said.copied ? 'Copied. Paste it in a terminal:' : 'Run this in a terminal:'} <code>{said.command}</code></>}</p>
  </div>
}
