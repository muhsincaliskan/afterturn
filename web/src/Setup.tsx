import { useState } from 'react'
import type { FormEvent, ReactNode } from 'react'
import { Loading, PageTitle, Problem, When, useRefreshOnReturn } from './ui'
import { postHome, useResource } from './data'
import type { Setup, SyncStatus } from './data'

const newRepository = 'https://github.com/new?name=afterturn-home&visibility=private&description=My+Afterturn+memory'

/** What to do after opening Afterturn for the first time, and where syncing is managed later. */
export function SetupPage({ onSync }: { onSync: () => void }) {
  const setup = useResource<Setup>('/api/setup')
  const sync = useResource<SyncStatus>('/api/sync')
  const refresh = () => { setup.retry(); sync.retry() }
  const changed = () => { refresh(); onSync() }
  useRefreshOnReturn(refresh)
  if (setup.status === 'loading' || sync.status === 'loading') return <div className="page reading"><Loading text="Checking your setup…" /></div>
  if (setup.status === 'error') return <div className="page reading"><Problem message={setup.error} retry={refresh} /></div>
  if (sync.status === 'error') return <div className="page reading"><Problem message={sync.error} retry={refresh} /></div>
  const { command, app, home, remote, identity, version } = setup.data
  const restart = app ? 'Then open Afterturn again, so it loads the project.' : <>Then run <code>{command} service install</code> again, so it loads the project.</>
  return <div className="page reading setup">
    <header className="reading-head">
      <PageTitle>Set up Afterturn</PageTitle>
      <p>{home ? <>Your memory is in <code>{home}</code>. It works on this computer without the steps below; each one adds something.</> : 'This vault is not in an Afterturn home, so it cannot sync.'}</p>
    </header>
    <ol className="steps">
      {home && <Step title="Keep it in a private repository">
        {remote ? <Synced remote={remote} status={sync.data} onChange={changed} /> : <Connect identity={identity} onChange={changed} />}
      </Step>}
      <Step title="Connect your agents">
        <p>Run this in a terminal. Claude Code, Codex and Copilot then share your skills and instructions, read this memory, and are asked for a handoff when they change a project. Files of yours that are already there are kept.</p>
        <Command text={[`${command} link`, `${command} mcp --apply`, `${command} hooks --apply`].join('\n')} />
        <p className="muted">For Copilot in VS Code, also run <code>{command} mcp --agent copilot --apply</code>. In Codex, run <code>/hooks</code> once to allow the hooks.</p>
      </Step>
      <Step title="Add a project">
        <p>Give it a short ID, a name and its folder. {restart}</p>
        <Command text={`${command} project add my-project --name "My project" --repo ~/code/my-project`} />
      </Step>
      {home && <Step title="On another computer">
        {remote ? <p>Install Afterturn there and open it. Choose <strong>Use my repository</strong> and paste <code>{remote}</code>. Then connect the agents there too.</p>
          : <p>First keep this home in a private repository, as above. Then install Afterturn on the other computer, open it, choose <strong>Use my repository</strong> and paste the same address.</p>}
        <details><summary>Without the Mac app</summary>
          <Command text={`git clone ${remote ?? '<repository address>'} ~/afterturn-home\nafterturn home use ~/afterturn-home\nafterturn service install`} />
        </details>
      </Step>}
      <Step title="Check it">
        <p>This tests every connection and says how to repair what does not work.</p>
        <Command text={`${command} doctor`} />
      </Step>
    </ol>
    <p className="muted">Afterturn {version}</p>
  </div>
}

function Step({ title, children }: { title: string; children: ReactNode }) {
  return <li><h2>{title}</h2>{children}</li>
}

function Command({ text }: { text: string }) {
  const [said, setSaid] = useState('')
  async function copy() {
    try { await navigator.clipboard.writeText(text); setSaid('Copied.') } catch { setSaid('Select the text to copy it.') }
  }
  return <div className="copy">
    <pre tabIndex={0}><code>{text}</code></pre>
    <button className="action-secondary" type="button" onClick={() => void copy()}>Copy</button>
    <span role="status">{said}</span>
  </div>
}

function Connect({ identity, onChange }: { identity: boolean; onChange: () => void }) {
  const { busy, error, run } = useChange(onChange)
  function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    const url = String(new FormData(event.currentTarget).get('url') ?? '').trim()
    void run(() => postHome('/api/setup/remote', { url }))
  }
  return <>
    <p>The repository is the copy that your other computers sync with. Until you connect one, everything stays on this computer.</p>
    {!identity && <>
      <p>Git needs your name for this. Set it once in a terminal, then return to this page:</p>
      <Command text={'git config --global user.name "Your name"\ngit config --global user.email "you@example.com"'} />
    </>}
    <p><a href={newRepository} target="_blank" rel="noreferrer">Create an empty private repository on GitHub</a>, without a README. Any other Git host works too. Then paste its address:</p>
    <form className="connect" onSubmit={submit}>
      <label htmlFor="remote-url">Repository address</label>
      <div>
        <input id="remote-url" name="url" required autoComplete="off" autoCapitalize="none" spellCheck={false} placeholder="git@github.com:you/afterturn-home.git" aria-describedby={error ? 'remote-error' : undefined} />
        <button className="action-primary" type="submit" disabled={busy}>{busy ? 'Connecting…' : 'Connect and sync'}</button>
      </div>
      {error && <p className="setup-error" id="remote-error" role="alert">{error}</p>}
    </form>
  </>
}

function Synced({ remote, status, onChange }: { remote: string; status: SyncStatus; onChange: () => void }) {
  const { busy, error, run } = useChange(onChange)
  const problem = error ?? status.error
  return <>
    <p>Connected to <code>{remote}</code>. {status.synced_at && <>Last synced <When value={status.synced_at} />.</>}</p>
    <p>Afterturn commits, pulls and pushes by itself every few minutes while it runs. If the same note changed on two computers, it stops and names the file, and both versions are kept.</p>
    {problem && <p className="setup-error" role="alert">{problem}</p>}
    <button className="action-secondary" type="button" disabled={busy} onClick={() => void run(() => postHome('/api/sync', {}))}>{busy ? 'Syncing…' : 'Sync now'}</button>
  </>
}

function useChange(onChange: () => void) {
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  async function run(change: () => Promise<string | null>) {
    setBusy(true)
    setError(null)
    setError(await change())
    setBusy(false)
    onChange()
  }
  return { busy, error, run }
}
