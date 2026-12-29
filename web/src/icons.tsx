import type { ReactNode } from 'react'

export type IconName = 'alert' | 'check' | 'external' | 'left' | 'mark' | 'refresh' | 'search'
const shape: Record<IconName, ReactNode> = {
  mark: <><path d="M3 13a5 5 0 0 1 5-5h12m-4-4 4 4-4 4"/><path d="M21 11a5 5 0 0 1-5 5H4m4-4-4 4 4 4"/></>,
  external: <><path d="M13 5h6v6m0-6-9 9"/><path d="M19 13v5a1 1 0 0 1-1 1H6a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1h5"/></>,
  search: <><circle cx="10.5" cy="10.5" r="5.5"/><path d="m15 15 5 5"/></>,
  left: <path d="M20 12H5m6-6-6 6 6 6"/>,
  refresh: <path d="M20 9a8 8 0 1 0 0 7m0-12v5h-5"/>,
  check: <path d="m5 12 4 4 10-10"/>,
  alert: <><path d="m12 4 9 16H3zM12 9v4"/><circle cx="12" cy="16.6" r=".4"/></>,
}
export function Icon({ name, className }: { name: IconName; className?: string }) {
  return <svg className={className} width="19" height="19" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.65" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">{shape[name]}</svg>
}
