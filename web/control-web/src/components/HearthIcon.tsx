import type { ReactNode, SVGProps } from 'react'

export type IconName =
  | 'overview'
  | 'global'
  | 'nodes'
  | 'serverGroups'
  | 'rooms'
  | 'users'
  | 'audit'
  | 'search'
  | 'plus'
  | 'refresh'
  | 'chevron'
  | 'back'
  | 'arrow'
  | 'check'
  | 'shield'
  | 'lock'
  | 'key'
  | 'x'
  | 'moon'
  | 'sun'
  | 'logout'
  | 'activity'
  | 'alert'
  | 'copy'
  | 'download'
  | 'clock'
  | 'spark'
  | 'more'
  | 'edit'

const PATHS: Record<IconName, ReactNode> = {
  global: (
    <>
      <circle cx="12" cy="12" r="8.5" />
      <path d="M3.7 12h16.6M12 3.5c2.4 2.3 3.6 5.1 3.6 8.5s-1.2 6.2-3.6 8.5c-2.4-2.3-3.6-5.1-3.6-8.5s1.2-6.2 3.6-8.5Z" />
    </>
  ),
  overview: (
    <>
      <rect x="4" y="4" width="6.5" height="6.5" rx="2" />
      <rect x="13.5" y="4" width="6.5" height="6.5" rx="2" />
      <rect x="4" y="13.5" width="6.5" height="6.5" rx="2" />
      <rect x="13.5" y="13.5" width="6.5" height="6.5" rx="2" />
    </>
  ),
  nodes: (
    <>
      <rect x="4" y="5" width="16" height="10.5" rx="2.2" />
      <path d="M8.2 19h7.6M12 15.5V19M8 9h.01M11 9h.01M8 11.6h6.5" />
    </>
  ),
  serverGroups: (
    <>
      <rect x="3.8" y="4.2" width="7" height="5.8" rx="1.6" />
      <rect x="3.8" y="14" width="7" height="5.8" rx="1.6" />
      <path d="M10.8 7.1h3.7a3 3 0 0 1 3 3v3.8a3 3 0 0 1-3 3h-3.7" />
      <path d="M6.6 7.1h.01M6.6 16.9h.01" />
    </>
  ),
  rooms: (
    <>
      <path d="M5 20V9.2A4.2 4.2 0 0 1 9.2 5h5.6A4.2 4.2 0 0 1 19 9.2V20M9 20v-6.2h6V20M8.8 10.2h6.4" />
    </>
  ),
  users: (
    <>
      <circle cx="9.2" cy="8.2" r="3" />
      <circle cx="16.4" cy="9" r="2.3" />
      <path d="M3.6 19.8c.1-3 2.3-4.8 5.6-4.8s5.5 1.8 5.6 4.8M15.3 15.2c2.5 0 4.4 1.3 5 3.7" />
    </>
  ),
  audit: (
    <>
      <path d="M7 3.8h7l4 4V19a1.5 1.5 0 0 1-1.5 1.5h-9A1.5 1.5 0 0 1 6 19V5.3A1.5 1.5 0 0 1 7.5 3.8Z" />
      <path d="M14 4v4h4M9 12h6M9 15.5h4.5" />
    </>
  ),
  search: (
    <>
      <circle cx="10.5" cy="10.5" r="6" />
      <path d="m15.1 15.1 4.4 4.4" />
    </>
  ),
  plus: <path d="M12 4.5v15M4.5 12h15" />,
  refresh: (
    <>
      <path d="M19.2 8.2A8 8 0 0 0 5.5 6.6L4 8.5M4.8 15.8a8 8 0 0 0 13.7 1.6l1.5-1.9" />
      <path d="M4 4.5v4h4M20 19.5v-4h-4" />
    </>
  ),
  chevron: <path d="m8.5 5.5 6.5 6.5-6.5 6.5" />,
  back: <path d="m14.5 5.5-6.5 6.5 6.5 6.5" />,
  arrow: <path d="M4.5 12h15M14 6.5l5.5 5.5-5.5 5.5" />,
  check: <path d="m5 12.2 4.3 4.2L19 6.8" />,
  shield: (
    <>
      <path d="M12 3.2 5.2 6v5c0 4.5 2.6 7.6 6.8 9.8 4.2-2.2 6.8-5.3 6.8-9.8V6L12 3.2Z" />
      <path d="m9 12 2.1 2.1 4.2-4.4" />
    </>
  ),
  lock: (
    <>
      <rect x="5.2" y="10" width="13.6" height="9.8" rx="2.4" />
      <path d="M8.3 10V7.8a3.7 3.7 0 0 1 7.4 0V10M12 14v2.1" />
    </>
  ),
  key: (
    <>
      <circle cx="8.2" cy="15.7" r="3.5" />
      <path d="m10.7 13.2 8.4-8.4M16.7 7.2 19 9.5M14.2 9.7l2 2" />
    </>
  ),
  x: <path d="m6 6 12 12M18 6 6 18" />,
  moon: <path d="M18.2 15.4A7.5 7.5 0 0 1 8.6 5.8a7.5 7.5 0 1 0 9.6 9.6Z" />,
  sun: (
    <>
      <circle cx="12" cy="12" r="3.5" />
      <path d="M12 2.8v2.1M12 19.1v2.1M2.8 12h2.1M19.1 12h2.1M5.5 5.5l1.5 1.5M17 17l1.5 1.5M18.5 5.5 17 7M7 17l-1.5 1.5" />
    </>
  ),
  logout: (
    <>
      <path d="M10 5H6.5a2 2 0 0 0-2 2v10a2 2 0 0 0 2 2H10M14.5 8l4 4-4 4M9 12h9.5" />
    </>
  ),
  activity: (
    <>
      <circle cx="12" cy="12" r="8.4" />
      <path d="M7.2 12h2.2l1.5-3.2 2.3 6.4 1.4-3.2h2.2" />
    </>
  ),
  alert: (
    <>
      <path d="M12 4.2 3.8 19h16.4L12 4.2Z" />
      <path d="M12 9.5v4.3M12 16.7h.01" />
    </>
  ),
  copy: (
    <>
      <rect x="8" y="8" width="11" height="11" rx="2" />
      <path d="M16 8V6.5A1.5 1.5 0 0 0 14.5 5h-8A1.5 1.5 0 0 0 5 6.5v8A1.5 1.5 0 0 0 6.5 16H8" />
    </>
  ),
  download: (
    <>
      <path d="M12 4v11M7.8 11.2 12 15.4l4.2-4.2M5 19.5h14" />
    </>
  ),
  clock: (
    <>
      <circle cx="12" cy="12" r="8.5" />
      <path d="M12 7.5v5l3.2 1.9" />
    </>
  ),
  spark: (
    <path d="M12 3.2c.7 5.1 2.8 7.2 8 8-5.2.8-7.3 2.9-8 8-.7-5.1-2.8-7.2-8-8 5.2-.8 7.3-2.9 8-8Z" />
  ),
  more: (
    <>
      <circle cx="5" cy="12" r="1" fill="currentColor" stroke="none" />
      <circle cx="12" cy="12" r="1" fill="currentColor" stroke="none" />
      <circle cx="19" cy="12" r="1" fill="currentColor" stroke="none" />
    </>
  ),
  edit: (
    <>
      <path d="m5 16.8-.7 3 3-.7L18.6 7.8l-2.4-2.4L5 16.8Z" />
      <path d="m14.7 6.9 2.4 2.4M4.5 20.5h5" />
    </>
  ),
}

interface Props extends Omit<SVGProps<SVGSVGElement>, 'name'> {
  name: IconName
  size?: number
}

export function HearthIcon({ name, size = 20, ...rest }: Props) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.7"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      {...rest}
    >
      {PATHS[name]}
    </svg>
  )
}

export function BrandMark({ size = 42 }: { size?: number }) {
  return (
    <span className="brand-mark" style={{ width: size, height: size }} aria-hidden="true">
      <svg viewBox="0 0 36 36" width={Math.round(size * 0.7)} height={Math.round(size * 0.7)} fill="none">
        <g
          fill="none"
          stroke="#eef3fc"
          strokeWidth="1.35"
          strokeLinecap="round"
          opacity="0.56"
        >
          <path d="M11.5 13.5 23 12.3M11.8 14.5l6.4 8.2M22.2 13.7l-3.8 8.2" />
        </g>
        <circle cx="11.4" cy="13.2" r="3.2" fill="#f6f9ff" />
        <circle cx="23.4" cy="12.1" r="3.2" fill="#9eb7e0" />
        <circle cx="18.2" cy="23.2" r="3.2" fill="#d28e6c" />
      </svg>
    </span>
  )
}
