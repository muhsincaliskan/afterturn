import { readFile } from 'node:fs/promises'
import AxeBuilder from '@axe-core/playwright'
import { expect, test } from '@playwright/test'
import type { Download, Page } from '@playwright/test'

const architectureDecision = 'Choose module boundaries for payment services'
const architectureSource = 'https://example.com/northstar/framework/blob/a8e4f90/docs/modules.md'
const drawioFixture = new URL('../../tests/fixtures/module-boundaries.drawio', import.meta.url)
const northstarAttachment = (name: string) =>
  `/api/projects/northstar/attachment?${new URLSearchParams({ path: `assets/${name}` })}`

async function expectOriginal(download: Download, filename: string) {
  expect(download.suggestedFilename()).toBe(filename)
  expect(await readFile(await download.path())).toEqual(await readFile(drawioFixture))
}

const audit = async (page: Page) => {
  const axe = await new AxeBuilder({ page }).withTags(['wcag2a', 'wcag2aa', 'wcag21aa']).analyze()
  expect(axe.violations.map(violation => violation.id)).toEqual([])
}
const pageWidth = (page: Page) => page.evaluate(() => document.documentElement.scrollWidth)

test('opens on the next step, what needs the developer and every project', async ({ page, context }) => {
  await context.grantPermissions(['clipboard-read', 'clipboard-write'])
  await page.setViewportSize({ width: 1440, height: 1000 })
  await page.goto('/')
  await expect(page.getByRole('heading', { level: 1, name: /Review the conflict path when a key is reused/ })).toBeFocused()
  await expect(page.getByText(/Codex handed over/)).toContainText('No commits since then.')
  await page.getByRole('button', { name: 'Claude' }).click()
  await expect(page.getByRole('status')).toContainText('Copied')
  expect(await page.evaluate(() => navigator.clipboard.readText())).toMatch(/^cd \/.+\/meridian && claude$/)
  const needs = page.getByRole('region', { name: 'Needs you' })
  await expect(needs.getByRole('link', { name: /Sort \d findings?/ })).toBeVisible()
  await expect(needs.getByRole('link', { name: /1 commit in Northstar Framework has no handoff/ })).toBeVisible()
  await expect(page.getByRole('region', { name: 'Other projects' }).getByRole('link', { name: /Sidetrack CLI/ })).toContainText('No handoff yet')
  await expect(page.getByRole('region', { name: 'Recently saved' }).getByRole('link', { name: /Keep provider calls.*Superseded/ })).toBeVisible()
  for (const colorScheme of ['light', 'dark'] as const) {
    await page.emulateMedia({ colorScheme })
    await audit(page)
    await page.screenshot({ path: test.info().outputPath(`today-${colorScheme}.png`) })
  }
  await page.setViewportSize({ width: 390, height: 844 })
  expect(await pageWidth(page)).toBe(390)
  await page.getByText('Next in').getByRole('link', { name: 'Meridian API' }).click()
  await expect(page.getByRole('heading', { level: 1, name: 'Meridian API' })).toBeVisible()
  await page.getByText('Earlier handoffs').click()
  await expect(page.getByText('Reproduce the double charge.')).toBeVisible()
})

test('browses and opens projects on the plate', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 1000 })
  await page.goto('/')
  const plate = page.getByRole('region', { name: 'All projects' })
  const folds = plate.getByRole('slider')
  await folds.focus()
  await page.keyboard.press('End')
  await expect(folds).toHaveAttribute('aria-valuetext', 'Sidetrack CLI')
  await expect(plate.getByText('nothing saved')).toBeVisible()
  await page.keyboard.press('Enter')
  await expect(page.getByRole('heading', { level: 1, name: 'Sidetrack CLI' })).toBeVisible()
  await expect(page.locator('.unfolding')).toHaveCount(0)
  await plate.getByRole('link', { name: 'Northstar Framework' }).click()
  await expect(page.getByRole('heading', { level: 1, name: 'Northstar Framework' })).toBeVisible()
})

test('holds hundreds of projects', async ({ page }) => {
  await page.route('**/api/today', async route => {
    const response = await route.fetch()
    const json = await response.json()
    for (let index = 0; index < 300; index++) json.projects.push({
      project: { id: `quiet-${index}`, name: `Quiet ${index}` }, records: index % 60,
      latest: { handoff: null, ref_state: 'unknown', commits_since: null, current_git: null },
      last_saved: new Date(Date.now() - (index + 1) * 86_400_000).toISOString(),
    })
    await route.fulfill({ response, json })
  })
  for (const width of [1440, 390]) {
    await page.setViewportSize({ width, height: 900 })
    await page.goto('/')
    const plate = page.getByRole('region', { name: 'All projects' })
    await expect(plate.locator('[data-fold]')).toHaveCount(303)
    expect((await plate.boundingBox())!.height).toBeLessThan(780)
    expect(await pageWidth(page)).toBe(width)
    await page.screenshot({ path: test.info().outputPath(`many-${width}.png`) })
  }
  await page.getByRole('button', { name: 'Show 294 more' }).click()
  await page.getByRole('searchbox').fill('quiet 299')
  await page.getByRole('searchbox').press('Enter')
  await expect(page.getByRole('list', { name: 'Projects' }).getByRole('link', { name: /Quiet 299/ })).toBeVisible()
})

test('keeps what an agent learned only after review', async ({ page }) => {
  await page.goto('/projects/meridian')
  await expect(page.getByRole('heading', { level: 1, name: 'Meridian API' })).toBeVisible()
  await expect(page.getByRole('link', { name: /The provider repeats/ })).toHaveCount(0)
  await page.getByRole('link', { name: 'Sort 2 findings from this project' }).click()
  const first = page.getByRole('article', { name: 'The provider repeats a timed-out request on its own' })
  const second = page.getByRole('article', { name: 'The sandbox accepts a reused key with a different amount' })
  await expect(page.getByRole('heading', { name: '2 findings to sort' })).toBeFocused()
  await expect(first).toContainText('Claimed by Codex in Meridian API')
  await audit(page)
  await page.screenshot({ path: test.info().outputPath('findings.png'), fullPage: true })
  await page.getByRole('button', { name: 'Discard' }).click()
  await expect(second).toBeFocused()
  await page.getByRole('button', { name: /^Undo: The provider/ }).click()
  await expect(first).toBeFocused()
  await page.getByRole('button', { name: 'Keep' }).click()
  await expect(second).toBeVisible()
  await page.getByRole('link', { name: 'Open the note' }).click()
  await expect(page.getByRole('heading', { name: 'The provider repeats a timed-out request on its own' })).toBeVisible()
  await expect(page.getByText('Learned by Codex during a handoff')).toBeVisible()
  await page.goto('/')
  await expect(page.getByRole('link', { name: /Sort 1 finding/ })).toBeVisible()
})

test('shows how a decision changed, what replaced it and which files it concerns', async ({ page }) => {
  await page.goto('/projects/meridian?q=retry')
  const hit = page.getByRole('region', { name: /Results for/ }).getByRole('link', { name: /Use idempotency keys/ })
  await expect(hit).toContainText('About src/retry.rs, which has changed lately')
  await hit.click()
  const versions = page.getByRole('region', { name: 'Versions' })
  await expect(versions).toContainText('Status went from proposed to accepted')
  await expect(versions.locator('ins')).toContainText('by retaining the result')
  await versions.getByRole('slider', { name: 'Version' }).press('ArrowLeft')
  await expect(versions).toContainText('You are reading an earlier version, proposed')
  await expect(page.locator('.prose')).toContainText('Keep retrying the same request.')
  await versions.getByRole('button', { name: 'Back to current' }).click()
  await expect(page.locator('.prose')).toContainText('request safe by retaining the result')
  const history = page.getByRole('region', { name: 'How it got here' })
  await expect(history).toContainText('Make payment retries safe to repeat.')
  await history.getByText('4 changed files seen in Git').click()
  await page.evaluate(() => document.fonts.ready)
  await page.screenshot({ path: test.info().outputPath('history.png'), fullPage: true })
  for (const colorScheme of ['light', 'dark'] as const) {
    await page.emulateMedia({ colorScheme })
    await audit(page)
  }
  await page.setViewportSize({ width: 390, height: 844 })
  expect(await pageWidth(page)).toBe(390)
  await history.getByRole('link', { name: 'Retry until the provider answers' }).click()
  await expect(history.getByRole('link', { name: 'Use idempotency keys for retries' })).toBeVisible()
})

test('shows a file, the decision it belongs to and its latest version', async ({ page }) => {
  await page.goto('/projects/meridian')
  const files = page.getByRole('region', { name: 'Files' })
  await expect(files.getByRole('link')).toHaveCount(2)
  await expect(files.getByRole('link', { name: /Retry screen 1/ })).toHaveCount(0)
  await page.goto('/projects/meridian?q=retry')
  await files.getByRole('link', { name: /Retry screen 1.*replaced/ }).click()
  await page.getByRole('link', { name: 'Open the latest' }).click()
  await expect(page.getByRole('heading', { level: 1, name: 'Retry screen 2' })).toBeVisible()
  const frame = page.locator('iframe')
  await expect(frame).toHaveAttribute('sandbox', 'allow-scripts')
  await expect(frame.contentFrame().getByRole('heading', { name: 'Checking the first attempt' })).toBeVisible()
  await expect(page.getByText('demos/retry-2.html')).toBeVisible()
  await audit(page)
  await page.setViewportSize({ width: 390, height: 844 })
  expect(await pageWidth(page)).toBe(390)
  await page.getByRole('link', { name: /Use idempotency keys/ }).click()
  await expect(files.getByRole('link', { name: /Retry flow/ })).toBeVisible()
})

test('searches every project and gives a chosen Personal note to agents', async ({ page }) => {
  await page.goto('/')
  await page.getByRole('searchbox', { name: 'Search every project' }).fill('retry')
  await page.getByRole('searchbox').press('Enter')
  const results = page.getByRole('region', { name: /Results for/ })
  await expect(results.getByRole('link', { name: /Use idempotency keys/ })).toContainText('Meridian API')
  await expect(results.getByRole('link', { name: /Choose module boundaries/ })).toContainText('Northstar Framework')

  await page.goto('/projects/personal/note/new')
  await page.getByLabel('Title').fill('How I like answers')
  await page.getByLabel('Markdown', { exact: true }).fill('Short, in Turkish.')
  await page.getByRole('button', { name: 'Save' }).click()
  const toggle = page.getByRole('checkbox', { name: 'Give to agents in every project' })
  await expect(toggle).not.toBeChecked()
  await toggle.click()
  await expect(toggle).toBeChecked()
  await page.screenshot({ path: test.info().outputPath('share.png'), fullPage: true })
  const axe = await new AxeBuilder({ page }).withTags(['wcag2a', 'wcag2aa', 'wcag21aa']).analyze()
  expect(axe.violations.map(violation => violation.id)).toEqual([])
  await page.goto('/projects/personal')
  await expect(page.getByRole('link', { name: /How I like answers/ })).toContainText('Given to agents')
  await page.getByRole('link', { name: /How I like answers/ }).click()
  await toggle.click()
  await expect(toggle).not.toBeChecked()
})

test('says when sync has stopped and why', async ({ page }) => {
  await page.route('**/api/sync', route => route.fulfill({ json: {
    enabled: true, synced_at: '2026-01-02T10:00:00Z', error: 'The same files changed here and on another machine.',
  } }))
  await page.goto('/')
  await page.getByText('Sync stopped').click()
  await expect(page.getByText('The same files changed here')).toBeVisible()
  await expect(page.getByText('Last synced 2 Jan 2026.')).toBeVisible()
})

test('shows first handoff, distinguishes evidence, and supports search and back', async ({ page }) => {
  await page.goto('/projects/meridian')
  await expect(page.getByRole('heading', { name: 'Meridian API' })).toBeVisible()
  await expect(page.getByRole('heading', { name: 'Next step' })).toBeVisible()
  await expect(page.getByText('Agent-reported result')).toBeVisible()
  await expect(page.getByRole('heading', { name: 'Local Git' })).toBeVisible()
  await expect(page.getByText('Branch and commit match.')).toBeVisible()
  await expect(page.getByRole('link', { name: 'Trace a request' })).toHaveAttribute('href', 'https://example.com/afterturn/example-skill')

  await page.getByRole('searchbox').fill('idempotency')
  await page.getByRole('searchbox').press('Enter')
  await expect(page.getByText('Results for')).toBeVisible()
  await page.getByRole('link', { name: 'Use idempotency keys for retries' }).click()
  await expect(page.getByRole('heading', { name: 'Use idempotency keys for retries' })).toBeVisible()
  await expect(page.getByRole('heading', { name: 'Why' })).toBeVisible()
  await page.goBack()
  await expect(page.getByRole('heading', { name: /Results for.*in Meridian API/ })).toBeVisible()
  await expect(page.getByRole('searchbox')).toHaveValue('idempotency')
})

test('keyboard, reduced motion, dark theme and narrow layout', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await page.emulateMedia({ colorScheme: 'dark', reducedMotion: 'reduce' })
  await page.goto('/projects/meridian')
  await expect(page.getByRole('heading', { name: 'Meridian API' })).toBeFocused()
  await page.getByRole('button', { name: 'Copilot' }).focus()
  await page.keyboard.press('Tab')
  await expect(page.getByText('What changed')).toBeFocused()
  expect(await page.getByText('What changed').evaluate(node => getComputedStyle(node).outlineStyle)).not.toBe('none')
  await page.keyboard.press('Enter')
  await expect(page.getByText('Added an idempotency key and covered the timeout path.')).toBeVisible()
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(390)
  expect(await page.locator(':root').evaluate(node => getComputedStyle(node).getPropertyValue('--canvas').trim())).toBe('#22252f')
  const axe = await new AxeBuilder({ page }).withTags(['wcag2a', 'wcag2aa', 'wcag21aa']).analyze()
  expect(axe.violations.map(violation => violation.id)).toEqual([])
  await page.screenshot({ path: test.info().outputPath('mobile-dark.png'), fullPage: true })
})

test('empty and unavailable states are distinct and recoverable', async ({ page }) => {
  await page.goto('/projects/sidetrack')
  await expect(page.getByRole('heading', { name: 'No handoff yet' })).toBeVisible()
  await expect(page.getByText('No notes yet.', { exact: false })).toBeVisible()
  await expect(page.getByText('No tools linked.', { exact: false })).toBeVisible()

  await page.route('**/api/projects/meridian', route => route.fulfill({
    status: 503, json: { error: 'Memory is unavailable.' },
  }), { times: 1 })
  await page.getByRole('link', { name: 'Meridian API' }).click()
  await expect(page.getByRole('alert')).toContainText('Memory is unavailable.')
  await page.getByRole('button', { name: 'Try again' }).click()
  await expect(page.getByRole('heading', { name: 'Next step' })).toBeVisible()
})

test('desktop light layout meets accessibility checks', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 1000 })
  await page.emulateMedia({ colorScheme: 'light' })
  await page.goto('/projects/meridian')
  await expect(page.getByText('Make payment retries safe to repeat.')).toBeVisible()
  const axe = await new AxeBuilder({ page }).withTags(['wcag2a', 'wcag2aa', 'wcag21aa']).analyze()
  expect(axe.violations.map(violation => violation.id)).toEqual([])
  await page.screenshot({ path: test.info().outputPath('desktop-light.png'), fullPage: true })
})

test('opens the architecture decision, its vault diagram and related project', async ({ page }) => {
  await page.setViewportSize({ width: 1920, height: 1080 })
  await page.emulateMedia({ colorScheme: 'light' })
  await page.goto('/projects/northstar')
  await page.getByRole('searchbox').fill('module boundaries')
  await page.getByRole('searchbox').press('Enter')
  await page.getByRole('link', { name: architectureDecision }).click()
  await expect(page.getByRole('heading', { name: architectureDecision })).toBeFocused()
  const details = page.getByLabel('Decision details')
  await expect(details.getByText('Northstar Framework', { exact: true })).toBeVisible()
  await expect(details.getByText('Accepted', { exact: true })).toBeVisible()
  await expect(details.getByRole('link', { name: architectureSource })).toHaveAttribute('href', architectureSource)
  await expect(page.getByRole('heading', { name: 'Rationale' })).toBeVisible()
  await expect(page.getByRole('heading', { name: 'Open question' })).toBeVisible()
  await expect(page.getByText('Should the first provider adapter own retry timing', { exact: false })).toBeVisible()

  const image = page.getByRole('img', { name: 'Meridian API and provider adapters depend on the payment core' })
  const diagramLink = page.getByRole('link', { name: 'Open the diagram' })
  const diagramPath = northstarAttachment('module-boundaries.svg')
  await expect(image).toHaveAttribute('src', diagramPath)
  await expect.poll(() => image.evaluate(node => (node as HTMLImageElement).naturalWidth)).toBeGreaterThan(0)
  expect((await image.boundingBox())?.width).toBeGreaterThan(900)
  const paragraph = await page.getByText('Keep payment rules independent', { exact: false }).boundingBox()
  if (!paragraph) throw new Error('The note body must be visible')
  expect(paragraph.width).toBeLessThan(780)
  expect(paragraph.x).toBeLessThan(120)
  await expect(diagramLink).toHaveAttribute('href', diagramPath)
  await page.screenshot({ path: test.info().outputPath('decision-desktop-light.png'), fullPage: true })
  const diagramResponse = page.waitForResponse(response => response.url().endsWith(diagramPath))
  await diagramLink.click()
  expect((await diagramResponse).headers()['content-type']).toContain('image/svg+xml')
  await page.goBack()

  await page.setViewportSize({ width: 390, height: 844 })
  await page.emulateMedia({ colorScheme: 'dark', reducedMotion: 'reduce' })
  await expect(details.getByText('Accepted', { exact: true })).toBeVisible()
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(390)
  const axe = await new AxeBuilder({ page }).withTags(['wcag2a', 'wcag2aa', 'wcag21aa']).analyze()
  expect(axe.violations.map(violation => violation.id)).toEqual([])
  await page.screenshot({ path: test.info().outputPath('decision-mobile-dark.png'), fullPage: true })

  await page.getByRole('link', { name: 'rollout checklist' }).click()
  await expect(page.getByRole('heading', { name: 'Boundary rollout checklist' })).toBeVisible()
  await page.goBack()
  await details.getByRole('link', { name: 'Meridian API' }).click()
  await expect(page.getByRole('heading', { name: 'Meridian API' })).toBeVisible()
})

test('downloads editable originals and discloses their SVG preview on demand', async ({ page }) => {
  await page.goto('/projects/northstar')
  await page.getByRole('link', { name: architectureDecision }).click()
  const toggle = page.getByRole('button', { name: 'Preview diagram for module-boundaries.drawio' })
  const preview = page.getByRole('img', { name: 'Preview of module-boundaries.drawio' })
  await expect(toggle).toHaveAttribute('aria-expanded', 'false')
  await expect(preview).toHaveCount(0)
  await toggle.press('Enter')
  await expect(preview).toHaveAttribute('src', northstarAttachment('module-boundaries.svg'))
  await expect.poll(() => preview.evaluate(node => (node as HTMLImageElement).naturalWidth)).toBeGreaterThan(0)
  const hidePreview = page.getByRole('button', { name: 'Hide preview for module-boundaries.drawio' })
  await expect(hidePreview).toHaveAttribute('aria-expanded', 'true')
  await hidePreview.press('Enter')
  await expect(preview).toHaveCount(0)

  const download = page.waitForEvent('download')
  await page.getByRole('link', { name: 'Download editable diagram' }).click()
  await expectOriginal(await download, 'module-boundaries.drawio')
  await expect(page.getByRole('heading', { name: architectureDecision })).toBeVisible()
})

test('uses a PNG fallback and keeps a drawio original downloadable without a preview', async ({ page }) => {
  await page.goto('/projects/northstar')
  await page.getByRole('link', { name: 'Boundary rollout checklist' }).click()
  const preview = page.getByRole('img', { name: 'Rollout diagram' })
  await expect(preview).toHaveAttribute('src', northstarAttachment('rollout.png'))
  await expect.poll(() => preview.evaluate(node => (node as HTMLImageElement).naturalWidth)).toBeGreaterThan(0)
  await expect(page.getByText('No preview available.', { exact: true })).toBeVisible()
  await expect(page.getByRole('img', { name: 'Draft diagram' })).toHaveCount(0)
  const download = page.waitForEvent('download')
  await page.getByRole('link', { name: 'Download draft.drawio' }).click()
  await expectOriginal(await download, 'draft.drawio')
})

test('follows a superseded decision to its successor without classifying legacy records', async ({ page }) => {
  await page.goto('/projects/northstar')
  await page.getByRole('link', { name: 'Keep provider calls in the payment core' }).click()
  const details = page.getByLabel('Decision details')
  await expect(details.getByText('Superseded', { exact: true })).toBeVisible()
  await details.getByRole('link', { name: 'View successor' }).click()
  await expect(page.getByRole('heading', { name: architectureDecision })).toBeVisible()
  await page.goBack()
  await expect(page.getByRole('heading', { name: 'Keep provider calls in the payment core' })).toBeVisible()

  await page.goto('/projects/meridian')
  await page.getByRole('link', { name: 'Refund by hand' }).click()
  await expect(page.getByText('Support approves each refund.')).toBeVisible()
  await expect(details.getByText('Status', { exact: true })).toHaveCount(0)
})

test('reports missing diagrams and keeps unsafe evidence links inert', async ({ page, baseURL }) => {
  const requests: string[] = []
  const unsafeSource = 'javascript:alert(1)'
  page.on('request', request => {
    const url = new URL(request.url())
    if (request.resourceType() === 'image') {
      requests.push(url.href)
    }
  })
  await page.route('**/api/projects/meridian/note?*', route => route.fulfill({ json: {
    path: 'decisions/image-check.md', title: 'Image check', kind: 'decision', revision: 'synthetic',
    decision: { status: 'proposed', source: unsafeSource },
    markdown: [
      '![Missing image](../assets/missing.png)',
      '![Remote image](https://example.com/remote.png)',
      '![Cross-project path](../../northstar/assets/module-boundaries.png)',
      '![Cross-project API](/api/projects/northstar/attachment?path=assets%2Fmodule-boundaries.png)',
      '![Encoded path](../assets/%2e%2e/notes/private.md)',
      '[Cross-project diagram](../../northstar/assets/module-boundaries.png)',
      '[![Editable linked image](../assets/draft.drawio)](../assets/draft.drawio)',
    ].join('\n\n'),
  } }))
  await page.goto('/projects/meridian/note?path=decisions%2Fimage-check.md')
  const details = page.getByLabel('Decision details')
  await expect(details.getByText('Proposed', { exact: true })).toBeVisible()
  await expect(details.getByText(unsafeSource, { exact: true })).toBeVisible()
  await expect(details.getByRole('link', { name: unsafeSource })).toHaveCount(0)
  await expect(page.getByText('Image unavailable', { exact: true })).toHaveCount(5)
  await expect(page.getByText('Missing image', { exact: true })).toBeVisible()
  await expect(page.getByRole('img')).toHaveCount(0)
  await expect(page.getByText('Cross-project diagram', { exact: true })).toBeVisible()
  await expect(page.getByRole('link', { name: 'Cross-project diagram' })).toHaveCount(0)
  const linkedImage = page.getByRole('link', { name: 'Editable linked image' })
  await expect(linkedImage).toHaveAttribute('download', 'draft.drawio')
  await expect(linkedImage.locator('a')).toHaveCount(0)
  expect(requests).toEqual([`${baseURL}/api/projects/meridian/attachment?path=assets%2Fmissing.png`])
})

test('creates, cancels an edit, and reclassifies a Markdown note into a local skill', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 1000 })
  await page.emulateMedia({ colorScheme: 'light' })
  await page.goto('/projects/meridian')
  await page.getByRole('link', { name: 'Add record' }).click()
  await expect(page.getByRole('heading', { name: 'New record' })).toBeFocused()
  const title = page.getByRole('textbox', { name: 'Title', exact: true })
  const markdown = page.getByRole('textbox', { name: 'Markdown', exact: true })
  await title.fill('Trace checkout retries')
  await markdown.fill('## First pass\n\nOpen the request trace.')
  await expect(page.getByRole('region', { name: 'Preview' }).getByRole('heading', { name: 'First pass' })).toBeVisible()
  await page.getByRole('button', { name: 'Save', exact: true }).click()
  await expect(page.getByRole('heading', { name: 'Trace checkout retries' })).toBeVisible()
  const canonical = page.url()

  await page.getByRole('link', { name: 'Edit record' }).click()
  await title.fill('Discard this edit')
  await page.getByRole('button', { name: 'Cancel' }).click()
  await expect(page.getByRole('heading', { name: 'Trace checkout retries' })).toBeVisible()
  await page.getByRole('link', { name: 'Edit record' }).click()
  await expect(title).toHaveValue('Trace checkout retries')
  await title.fill('Trace checkout retry failures')
  await markdown.fill('## Run the trace\n\nCheck for the original request and its retry before comparing attempt IDs.')
  await page.getByRole('combobox', { name: 'Record type' }).selectOption('skill')
  await page.getByRole('searchbox', { name: 'Filter supporting notes' }).fill('release checklist')
  await page.getByRole('checkbox', { name: /Release checklist/ }).check()
  await expect(page.getByText('1 selected', { exact: true })).toBeVisible()
  const audit = () => new AxeBuilder({ page }).withTags(['wcag2a', 'wcag2aa', 'wcag21aa']).analyze()
  expect((await audit()).violations.map(violation => violation.id)).toEqual([])
  await page.screenshot({ path: test.info().outputPath('editor-desktop-light.png'), fullPage: true })

  await page.setViewportSize({ width: 390, height: 844 })
  await page.emulateMedia({ colorScheme: 'dark', reducedMotion: 'reduce' })
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(390)
  expect((await audit()).violations.map(violation => violation.id)).toEqual([])
  await page.screenshot({ path: test.info().outputPath('editor-mobile-dark.png'), fullPage: true })
  await page.getByRole('button', { name: 'Save', exact: true }).click()
  await expect(page.getByRole('heading', { name: 'Trace checkout retry failures' })).toBeVisible()
  await expect(page).toHaveURL(canonical)
  await expect(page.getByRole('heading', { name: 'Run the trace' })).toBeVisible()
  await page.getByLabel('Skill details').getByRole('link', { name: 'Release checklist' }).click()
  await expect(page.getByRole('heading', { name: 'Release checklist' })).toBeVisible()

  await page.route('**/api/projects/meridian', async route => {
    const response = await route.fetch()
    const json = await response.json()
    json.tools.push(
      { id: 'duplicate', kind: 'skill', name: 'Legacy shortcut', source: canonical, usage: 'Old shortcut.' },
      { id: 'external', kind: 'skill', name: 'Trace checkout retry failures', source: 'https://example.org/trace', usage: 'External reference.' },
      { id: 'mcp', kind: 'mcp', name: 'Registered MCP', source: canonical, usage: 'Still registered.' },
    )
    await route.fulfill({ response, json })
  })
  await page.getByRole('link', { name: 'Back to project' }).click()
  const tools = page.getByRole('region', { name: 'Tools' })
  await expect(tools.getByRole('link', { name: /Trace checkout retry failures Local skill/ })).toHaveAttribute('href', new URL(canonical).pathname + new URL(canonical).search)
  await expect(tools.getByRole('link', { name: 'Legacy shortcut' })).toHaveCount(0)
  await expect(tools.getByRole('link', { name: 'Trace checkout retry failures', exact: true })).toHaveAttribute('href', 'https://example.org/trace')
  await expect(tools.getByRole('link', { name: 'Registered MCP' })).toBeVisible()
})

test('creates scoped instructions and supports decisions in Personal', async ({ page }) => {
  await page.goto('/projects/meridian')
  await page.getByRole('link', { name: 'Add record' }).click()
  await page.getByRole('combobox', { name: 'Record type' }).selectOption('instruction')
  await page.getByRole('textbox', { name: 'Title', exact: true }).fill('Checkout directory instructions')
  await page.getByRole('textbox', { name: 'Directory scope' }).fill('packages/checkout')
  await page.getByRole('textbox', { name: 'Markdown', exact: true }).fill('Validate response schemas before changing a checkout route.')
  await page.getByRole('button', { name: 'Save', exact: true }).click()
  await expect(page.getByRole('heading', { name: 'Checkout directory instructions' })).toBeVisible()
  await expect(page.getByLabel('Instruction details')).toContainText('packages/checkout')
  await page.getByRole('link', { name: 'Back to project' }).click()
  await expect(page.getByRole('region', { name: 'Instructions' }).getByRole('link', { name: /Checkout directory instructions/ })).toBeVisible()

  await page.getByRole('link', { name: 'Personal notes' }).click()
  await page.getByRole('link', { name: 'Add record' }).click()
  await page.getByRole('combobox', { name: 'Record type' }).selectOption('decision')
  await page.getByRole('textbox', { name: 'Title', exact: true }).fill('Retain checkout audit events')
  await page.getByRole('textbox', { name: 'Markdown', exact: true }).fill('Keep audit events separate from the request log.')
  await page.getByRole('button', { name: 'Save', exact: true }).click()
  await expect(page.getByRole('heading', { name: 'Retain checkout audit events' })).toBeVisible()
  await expect(page.getByLabel('Decision details')).toContainText('Personal')
  await page.getByRole('link', { name: 'Edit record' }).click()
  await expect(page.getByRole('combobox', { name: 'Record type' })).toBeDisabled()
})

test('keeps a draft across save failures and requires review before a conflicted save', async ({ page }) => {
  await page.goto('/projects/meridian')
  await page.getByRole('link', { name: 'Add record' }).click()
  const title = page.getByRole('textbox', { name: 'Title', exact: true })
  const markdown = page.getByRole('textbox', { name: 'Markdown', exact: true })
  const save = page.getByRole('button', { name: 'Save', exact: true })
  await title.fill('Concurrent Markdown example')
  await markdown.fill('Original text.')
  await save.click()
  await expect(page.getByRole('heading', { name: 'Concurrent Markdown example' })).toBeVisible()
  const canonical = page.url()
  const recordUrl = new URL(canonical)
  const path = recordUrl.searchParams.get('path')
  if (!path) throw new Error('A saved record must return its canonical path')
  const endpoint = '/api/projects/meridian/note'
  const reader = `${endpoint}?${new URLSearchParams({ path })}`
  const initial = await (await page.request.get(reader)).json()

  await page.getByRole('link', { name: 'Edit record' }).click()
  await markdown.fill('Draft text from the dashboard.')
  await page.route('**/api/projects/meridian/note', route => route.fulfill({ status: 503, json: { error: 'The store is unavailable.' } }), { times: 1 })
  await save.click()
  await expect(page.getByRole('alert')).toContainText('The store is unavailable.')
  await expect(markdown).toHaveValue('Draft text from the dashboard.')
  const changedExternally = await page.request.post(endpoint, {
    data: { kind: 'note', path, revision: initial.revision, title: 'Externally edited title', markdown: 'A newer version from a second client.' },
    headers: { Origin: recordUrl.origin },
  })
  expect(changedExternally.ok()).toBe(true)

  await save.click()
  await expect(page.getByRole('alert')).toHaveText('This note changed after you started editing.')
  await page.reload()
  await expect(markdown).toHaveValue('Draft text from the dashboard.')
  await expect(title).toHaveValue('Concurrent Markdown example')
  await expect(save).toBeDisabled()
  await page.getByRole('button', { name: 'Review saved version' }).click()
  await expect(page.getByLabel('Saved Markdown')).toHaveText('A newer version from a second client.')
  await title.fill('Externally edited title')
  await markdown.fill('A newer version from a second client.\n\nDraft text from the dashboard.')
  await page.getByRole('button', { name: 'Use this revision for my draft' }).click()
  await expect(save).toBeEnabled()
  expect((await (await page.request.get(reader)).json()).revision).toBe((await changedExternally.json()).revision)
  await save.click()
  await expect(page).toHaveURL(canonical)
  await expect(page.getByRole('heading', { name: 'Externally edited title' })).toBeVisible()
  await expect(page.getByText('A newer version from a second client.')).toBeVisible()
  await expect(page.getByText('Draft text from the dashboard.')).toBeVisible()
})

test('guides the first setup and connects a repository', async ({ page, context }) => {
  await context.grantPermissions(['clipboard-read', 'clipboard-write'])
  const command = '/Applications/Afterturn.app/Contents/MacOS/afterturn'
  const url = 'git@github.com:me/afterturn-home.git'
  let remote: string | null = null
  let empty = false
  await page.route('**/api/setup', route => route.fulfill({ json: { version: '0.1.0', command, app: true, home: '/Users/me/afterturn-home', remote, identity: true } }))
  await page.route('**/api/sync', route => route.fulfill({ json: { enabled: true, remote: Boolean(remote), synced_at: remote && new Date().toISOString(), error: null } }))
  await page.route('**/api/setup/remote', route => {
    expect(route.request().postDataJSON()).toEqual({ url })
    if (!empty) return route.fulfill({ status: 409, json: { error: 'This repository is not empty, so nothing was connected.' } })
    remote = url
    return route.fulfill({ json: { enabled: true, remote: true, synced_at: new Date().toISOString(), error: null } })
  })
  await page.setViewportSize({ width: 1440, height: 1000 })
  await page.goto('/')
  await page.getByRole('navigation', { name: 'Main' }).getByRole('link', { name: 'Setup' }).click()
  await expect(page.getByRole('heading', { level: 1, name: 'Set up Afterturn' })).toBeFocused()
  await page.getByRole('button', { name: 'Copy' }).first().click()
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(['link', 'mcp --apply', 'hooks --apply'].map(part => `${command} ${part}`).join('\n'))
  await page.getByLabel('Repository address').fill(url)
  await page.getByRole('button', { name: 'Connect and sync' }).click()
  await expect(page.getByRole('alert')).toContainText('not empty')
  for (const colorScheme of ['light', 'dark'] as const) {
    await page.emulateMedia({ colorScheme })
    await audit(page)
  }
  empty = true
  await page.getByRole('button', { name: 'Connect and sync' }).click()
  await expect(page.getByText('Last synced just now')).toBeVisible()
  await expect(page.getByRole('button', { name: 'Sync now' })).toBeVisible()
  await expect(page.getByRole('banner')).toContainText('Synced just now')
  await audit(page)
  await page.setViewportSize({ width: 390, height: 844 })
  expect(await pageWidth(page)).toBe(390)
})
