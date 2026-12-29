export type Piece = { kind: 'same' | 'added' | 'removed'; text: string }
const mostCells = 250_000

function words(before: string, after: string): Piece[] {
  const a = before.split(/(\s+)/), b = after.split(/(\s+)/)
  if (a.length * b.length > mostCells) return [{ kind: 'removed', text: before }, { kind: 'added', text: after }]
  const common = Array.from({ length: a.length + 1 }, () => new Uint32Array(b.length + 1))
  for (let i = a.length - 1; i >= 0; i--) for (let j = b.length - 1; j >= 0; j--) {
    common[i][j] = a[i] === b[j] ? common[i + 1][j + 1] + 1 : Math.max(common[i + 1][j], common[i][j + 1])
  }
  const pieces: Piece[] = []
  const add = (kind: Piece['kind'], text: string) => {
    const last = pieces.at(-1)
    if (last?.kind === kind) last.text += text
    else pieces.push({ kind, text })
  }
  let i = 0, j = 0
  while (i < a.length || j < b.length) {
    if (i < a.length && j < b.length && a[i] === b[j]) { add('same', a[i++]); j++ }
    else if (i < a.length && (j >= b.length || common[i + 1][j] >= common[i][j + 1])) add('removed', a[i++])
    else add('added', b[j++])
  }
  return pieces
}

/** The changed passages of a unified diff, compared word by word. */
export function changedPassages(diff: string): Piece[][] {
  const passages: Piece[][] = []
  let removed: string[] = [], added: string[] = []
  const close = () => {
    const before = removed.join('\n'), after = added.join('\n')
    if (before.trim() || after.trim()) {
      passages.push(before && after ? words(before, after) : [{ kind: before ? 'removed' : 'added', text: before || after }])
    }
    removed = []
    added = []
  }
  for (const line of diff.split('\n')) {
    if (line.startsWith('-')) {
      if (added.length) close()
      removed.push(line.slice(1))
    } else if (line.startsWith('+')) added.push(line.slice(1))
    else if (!line.startsWith('\\')) close()
  }
  close()
  return passages
}
