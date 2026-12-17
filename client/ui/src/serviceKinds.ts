import type { ServiceKind } from './types';

/** 服务类型的展示名、默认端口与打开方式提示。 */
export const SERVICE_KIND_META: Record<
  ServiceKind,
  { label: string; defaultPort: number; hint: string }
> = {
  http: { label: 'HTTP', defaultPort: 80, hint: '浏览器打开' },
  https: { label: 'HTTPS', defaultPort: 443, hint: '浏览器打开（自签证书会提示）' },
  rdp: { label: '远程桌面', defaultPort: 3389, hint: '调用 mstsc' },
  ssh: { label: 'SSH', defaultPort: 22, hint: '在新终端里 ssh' },
  smb: { label: '共享文件夹', defaultPort: 445, hint: '资源管理器打开 \\\\主机' },
  custom: { label: '自定义', defaultPort: 0, hint: '只复制地址，不自动打开' },
};

export const SERVICE_KIND_ORDER: ServiceKind[] = [
  'http',
  'https',
  'rdp',
  'ssh',
  'smb',
  'custom',
];

export function serviceKindMeta(kind: ServiceKind) {
  return SERVICE_KIND_META[kind] ?? SERVICE_KIND_META.custom;
}