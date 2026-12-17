import type { ReactNode, SVGProps } from 'react';

export type HearthIconName =
  | 'overview'
  | 'sun'
  | 'rooms'
  | 'friends'
  | 'device'
  | 'settings'
  | 'search'
  | 'bell'
  | 'chevron'
  | 'arrow'
  | 'plus'
  | 'check'
  | 'shield'
  | 'eye'
  | 'eye-off'
  | 'more'
  | 'back'
  | 'spark'
  | 'lock'
  | 'book'
  | 'key'
  | 'x'
  | 'wifi'
  | 'moon'
  | 'refresh'
  | 'logout'
  | 'link'
  | 'activity'
  | 'info'
  | 'server'
  | 'mail'
  | 'folder'
  | 'palette'
  | 'power'
  | 'loop'
  | 'clock'
  | 'external'
  | 'share'
  | 'download';

const PATHS: Record<HearthIconName, ReactNode> = {
  overview: (
    <path d="M4.5 10.6 12 4.2l7.5 6.4V19a1.3 1.3 0 0 1-1.3 1.3h-4.1v-5.4H9.9v5.4H5.8A1.3 1.3 0 0 1 4.5 19v-8.4Z" />
  ),
  sun: (
    <>
      <circle cx="12" cy="12" r="3.5" />
      <path d="M12 2.8v2.1M12 19.1v2.1M2.8 12h2.1M19.1 12h2.1M5.5 5.5l1.5 1.5M17 17l1.5 1.5M18.5 5.5 17 7M7 17l-1.5 1.5" />
    </>
  ),
  rooms: (
    <path d="M4 20V6.2a1.7 1.7 0 0 1 1.7-1.9h7.6A1.7 1.7 0 0 1 15 6.2V20M15 9.5h3.1a1.4 1.4 0 0 1 1.4 1.4V20M3 20h18M11.2 11.6h.01" />
  ),
  friends: (
    <>
      <path d="M15.5 20v-1.7a3.7 3.7 0 0 0-3.7-3.7H7.2a3.7 3.7 0 0 0-3.7 3.7V20M9.5 10.7a3.6 3.6 0 1 0 0-7.2 3.6 3.6 0 0 0 0 7.2ZM20.4 20v-1.7a3.7 3.7 0 0 0-2.8-3.6M15.2 3.8a3.6 3.6 0 0 1 0 7" />
    </>
  ),
  device: (
    <>
      <rect x="3.5" y="5" width="17" height="11.2" rx="1.8" />
      <path d="M8.2 20h7.6M12 16.2V20" />
    </>
  ),
  settings: (
    <>
      <path d="M4 7.2h9.2M16.6 7.2H20M4 16.8h3.2M10.7 16.8H20M4 12h2.4M9.8 12H20" />
      <circle cx="14.5" cy="7.2" r="2.1" />
      <circle cx="8.5" cy="16.8" r="2.1" />
      <circle cx="7.5" cy="12" r="2.1" />
    </>
  ),
  search: (
    <>
      <circle cx="10.5" cy="10.5" r="6" />
      <path d="m15.1 15.1 4.4 4.4" />
    </>
  ),
  bell: (
    <>
      <path d="M6.2 9.2a5.8 5.8 0 0 1 11.6 0c0 5 2 6.1 2 6.1H4.2s2-1.1 2-6.1ZM10 19.8h4" />
    </>
  ),
  chevron: <path d="m8.5 5.5 6.5 6.5-6.5 6.5" />,
  arrow: <path d="M4.5 12h15M14 6.5l5.5 5.5-5.5 5.5" />,
  plus: <path d="M12 4.5v15M4.5 12h15" />,
  check: <path d="m5 12.2 4.3 4.2L19 6.8" />,
  shield: (
    <>
      <path d="M12 3.2 5.2 6v5c0 4.5 2.6 7.6 6.8 9.8 4.2-2.2 6.8-5.3 6.8-9.8V6L12 3.2Z" />
      <path d="m9 12 2.1 2.1 4.2-4.4" />
    </>
  ),
  eye: (
    <>
      <path d="M2.8 12s3.4-6 9.2-6 9.2 6 9.2 6-3.4 6-9.2 6-9.2-6-9.2-6Z" />
      <circle cx="12" cy="12" r="2.6" />
    </>
  ),
  'eye-off': (
    <>
      <path d="M4 4.4 20 19.6M9.8 6.3A9.8 9.8 0 0 1 12 6c5.8 0 9.2 6 9.2 6a15.3 15.3 0 0 1-3 3.8M14.5 14.7a3 3 0 0 1-4.9-3.4M6.4 8.3A15.6 15.6 0 0 0 2.8 12s3.4 6 9.2 6c.7 0 1.3-.1 1.9-.2" />
    </>
  ),
  more: (
    <>
      <circle cx="5" cy="12" r="1" fill="currentColor" stroke="none" />
      <circle cx="12" cy="12" r="1" fill="currentColor" stroke="none" />
      <circle cx="19" cy="12" r="1" fill="currentColor" stroke="none" />
    </>
  ),
  back: <path d="m14.5 5.5-6.5 6.5 6.5 6.5" />,
  spark: (
    <path d="M12 3.2c.7 5.1 2.8 7.2 8 8-5.2.8-7.3 2.9-8 8-.7-5.1-2.8-7.2-8-8 5.2-.8 7.3-2.9 8-8Z" />
  ),
  lock: (
    <>
      <rect x="5.2" y="10" width="13.6" height="9.8" rx="2.4" />
      <path d="M8.3 10V7.8a3.7 3.7 0 0 1 7.4 0V10M12 14v2.1" />
    </>
  ),
  book: (
    <path d="M4 6.4c2.8-.6 5.5.1 8 2.1 2.5-2 5.2-2.7 8-2.1v11.8c-2.8-.5-5.5.1-8 2-2.5-1.9-5.2-2.5-8-2V6.4ZM12 8.5v11.6" />
  ),
  key: (
    <>
      <circle cx="8.2" cy="15.7" r="3.5" />
      <path d="m10.7 13.2 8.4-8.4M16.7 7.2 19 9.5M14.2 9.7l2 2" />
    </>
  ),
  x: <path d="m6 6 12 12M18 6 6 18" />,
  wifi: (
    <>
      <path d="M3.7 9.5a12.2 12.2 0 0 1 16.6 0M6.7 12.7a8 8 0 0 1 10.6 0M9.7 15.8a3.6 3.6 0 0 1 4.6 0" />
      <circle cx="12" cy="18.8" r=".75" fill="currentColor" stroke="none" />
    </>
  ),
  moon: (
    <path d="M18.2 15.4A7.5 7.5 0 0 1 8.6 5.8a7.5 7.5 0 1 0 9.6 9.6Z" />
  ),
  refresh: (
    <>
      <path d="M19.2 8.2A8 8 0 0 0 5.5 6.6L4 8.5M4.8 15.8a8 8 0 0 0 13.7 1.6l1.5-1.9" />
      <path d="M4 4.5v4h4M20 19.5v-4h-4" />
    </>
  ),
  logout: (
    <>
      <path d="M10 5H6.5a2 2 0 0 0-2 2v10a2 2 0 0 0 2 2H10M14.5 8l4 4-4 4M9 12h9.5" />
    </>
  ),
  link: (
    <>
      <path d="M9.5 14.5 14.5 9.5M8.2 17.8l-1 1a3.2 3.2 0 0 1-4.5-4.5l3-3a3.2 3.2 0 0 1 4.5 0M15.8 6.2l1-1a3.2 3.2 0 0 1 4.5 4.5l-3 3a3.2 3.2 0 0 1-4.5 0" />
    </>
  ),
  activity: (
    <path d="M3.5 12h4l2-5.5 4.5 11 2.5-5.5h4" />
  ),
  info: (
    <>
      <circle cx="12" cy="12" r="8.8" />
      <path d="M12 11v5.5M12 7.7h.01" />
    </>
  ),
  server: (
    <path d="M12 3.2 20 7.6v8.8L12 20.8 4 16.4V7.6L12 3.2ZM12 12l8-4.4M12 12 4 7.6M12 12v8.8" />
  ),
  mail: (
    <>
      <rect x="3" y="5.5" width="18" height="13" rx="2" />
      <path d="m4 7.5 8 5.2 8-5.2" />
    </>
  ),
  folder: (
    <path d="M3.5 7A1.5 1.5 0 0 1 5 5.5h4l2 2.2h8A1.5 1.5 0 0 1 20.5 9v8.8a1.5 1.5 0 0 1-1.5 1.5H5a1.5 1.5 0 0 1-1.5-1.5V7Z" />
  ),
  palette: (
    <>
      <path d="M12 3.2a8.8 8.8 0 1 0 0 17.6c1.2 0 1.9-.8 1.9-1.8 0-.5-.2-.9-.5-1.3-.3-.3-.4-.7-.4-1.1 0-.9.7-1.6 1.6-1.6h1.7a3.9 3.9 0 0 0 3.9-3.9c0-4.4-3.6-7.9-8.2-7.9Z" />
      <circle cx="8" cy="10" r="1.1" fill="currentColor" stroke="none" />
      <circle cx="11.5" cy="7.4" r="1.1" fill="currentColor" stroke="none" />
      <circle cx="15.6" cy="8.7" r="1.1" fill="currentColor" stroke="none" />
    </>
  ),
  power: <path d="M12 3.5v7.2M7.7 6.7a6.5 6.5 0 1 0 8.6 0" />,
  loop: (
    <path d="M17.5 4.5v3.7h-3.7M6.5 19.5v-3.7h3.7M19 11a7.2 7.2 0 0 0-12.8-4.5L4.5 8.2M5 13a7.2 7.2 0 0 0 12.8 4.5l1.7-1.7" />
  ),
  clock: (
    <>
      <circle cx="12" cy="12" r="8.6" />
      <path d="M12 7.3v4.9l3.1 1.8" />
    </>
  ),
  external: (
    <path d="M13.5 5H19v5.5M19 5l-8 8M10 6H6.2a1.7 1.7 0 0 0-1.7 1.7v10.1a1.7 1.7 0 0 0 1.7 1.7h10.1a1.7 1.7 0 0 0 1.7-1.7V14" />
  ),
  share: (
    <>
      <circle cx="17" cy="5.7" r="2.6" />
      <circle cx="7" cy="12" r="2.6" />
      <circle cx="17" cy="18.3" r="2.6" />
      <path d="m9.2 10.8 5.6-3.7M9.2 13.2l5.6 3.7" />
    </>
  ),
  download: (
    <path d="M12 4v11M8 11.5l4 4 4-4M4.5 19.5h15" />
  ),
};

interface Props extends Omit<SVGProps<SVGSVGElement>, 'name'> {
  name: HearthIconName;
  size?: number;
}

/** 统一几何线性图标：24px 网格、1.7px 圆角描边。 */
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
  );
}

/** 品牌图形：三个网络节点与稳定连接，表示中心、节点与受管设备。 */
export function BrandGlyph({
  size = 36,
  className,
}: {
  size?: number;
  className?: string;
}) {
  return (
    <svg
      className={className}
      width={size}
      height={size}
      viewBox="0 0 36 36"
      fill="none"
      aria-hidden="true"
    >
      <path
        d="M10.5 10.8 18 17l6-7M18 17l-4 8.4M18 17l7.2 6.2"
        fill="none"
        stroke="currentColor"
        strokeOpacity=".58"
        strokeWidth="1.8"
        strokeLinecap="round"
      />
      <circle cx="10.5" cy="10.8" r="3.1" fill="#fbbc04" />
      <circle cx="24" cy="10" r="3.1" fill="#f28b82" />
      <circle cx="14" cy="25.4" r="3.1" fill="#fff" />
      <circle cx="25.2" cy="23.2" r="3.1" fill="#c58af9" />
      <circle cx="18" cy="17" r="4.7" fill="#fff" />
      <circle cx="18" cy="17" r="2.2" fill="#0b57d0" />
    </svg>
  );
}

/** 品牌标识：深蓝几何底上的三节点网络图形。 */
export function BrandMark({ size = 42 }: { size?: number }) {
  return (
    <svg
      className="hearth-brand-mark"
      width={size}
      height={size}
      viewBox="0 0 48 48"
      fill="none"
      aria-hidden="true"
      style={{ flex: 'none' }}
    >
      <rect x="1" y="1" width="46" height="46" rx="15" fill="#0b57d0" />
      <path
        d="M16 16 24 23 32 14M24 23l-5.5 11M24 23l10 8.5"
        fill="none"
        stroke="#fff"
        strokeOpacity=".6"
        strokeWidth="2.2"
        strokeLinecap="round"
      />
      <circle cx="16" cy="16" r="4.2" fill="#fbbc04" />
      <circle cx="32" cy="14" r="4.2" fill="#f28b82" />
      <circle cx="18.5" cy="34" r="4.2" fill="#fff" />
      <circle cx="34" cy="31.5" r="4.2" fill="#c58af9" />
      <circle cx="24" cy="23" r="6.2" fill="#fff" />
      <circle cx="24" cy="23" r="3" fill="#0b57d0" />
    </svg>
  );
}
