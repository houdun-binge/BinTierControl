// 故障「人话卡」文案。
//
// 原则：错误码和技术文本只用于排查，主标题先说**用户遇到了什么事**，
// 再给一句能执行的下一步。文案与后端 `FaultCode::message/hint` 同义，
// 但更口语、更短——后端的 hint 会出现在日志与命令行，这里只服务界面。
//
// 同时支持按错误码（`E1001`）和按故障名（`kernel_missing`）查：
// `InstanceStatus.fault` 给的是名字，`IpcError` 给的是码，两条路径都要能落到卡上。

import type { FaultCodeName } from './types';

export interface FaultCopy {
  /** 人话标题：不要重复错误码，也不要把日志原文塞进来。 */
  title: string;
  /** 发生了什么：一到两句，解释影响。 */
  what: string;
  /** 用户下一步能做什么。 */
  next: string;
}

const BY_CODE: Record<string, FaultCopy> = {
  E1001: {
    title: '找不到要用的内核',
    what: '客户端固定使用 EasyTier 2.7.1，但本机尚未安装该版本。',
    next: '到「内核」页安装 EasyTier 2.7.1 后再启动。',
  },
  E1002: {
    title: '内核文件打不开',
    what: '内核文件缺失或已损坏，系统拒绝执行它。常见于杀毒软件隔离。',
    next: '重新导入内核；若文件仍存在，请先将 BinTierControl 目录加入安全软件白名单后重试。',
  },
  E1003: {
    title: '认不出这个内核',
    what: '内核能启动，但无法确认它支持哪些能力，为避免出错已停止。',
    next: '换一个官方渠道的内核版本；仍不行就到内核页重新校验文件。',
  },
  E1004: {
    title: '内核校验没通过',
    what: '文件内容与预期指纹不一致，可能下载不完整或被篡改，已阻止启动。',
    next: '删除该内核后重新下载或导入。',
  },
  E1005: {
    title: '这个内核版本不受支持',
    what: 'BinTierControl 客户端只使用 EasyTier 2.7.1，其它版本一律不允许安装或启动。',
    next: '在「内核」页安装 EasyTier 2.7.1；旧版本可直接卸载。',
  },
  E1006: {
    title: '内核下载失败',
    what: '网络中断、代理拦截或发布源暂时不可用，文件没有下载完整。',
    next: '检查网络或系统代理后重试；也可以手动下载再导入。',
  },
  E2001: {
    title: '内核没能启动',
    what: '系统拒绝创建进程，通常是路径、权限或被安全软件拦截。',
    next: '展开技术细节看日志末尾；确认内核文件存在且有执行权限。',
  },
  E2002: {
    title: '端口被占用了',
    what: '实例要监听的端口已被其它程序占用，两个程序不能同时用同一个端口。',
    next: '在实例设置里把 TCP / UDP 监听端口改成其它值（例如 11011）。',
  },
  E2003: {
    title: '内核反复崩溃，已停止重试',
    what: '自动重启连续失败多次，继续重试只会刷日志，所以先停了下来。',
    next: '查看日志定位原因，修好后手动启动；常见原因是端口冲突或配置错误。',
  },
  E2004: {
    title: '虚拟 IP 和别的实例撞了',
    what: '同一台机器上两个实例用了相同的虚拟地址，数据会走错地方。',
    next: '把其中一个实例改成自动分配，或换一个同网段内的其它地址。',
  },
  E3001: {
    title: '实例配置有不合法的字段',
    what: '保存的配置没有通过校验，实例无法按这份配置启动。',
    next: '打开实例设置，按提示修正高亮字段后保存。',
  },
  E3002: {
    title: '读不出网络密钥',
    what: '密钥在系统凭据里无法解密，可能换了系统账户或凭据被清理。',
    next: '编辑实例并重新输入网络密钥。',
  },
  E4001: {
    title: '内核暂时联系不上',
    what: '控制面没有响应，实例可能还在启动，也可能已经卡住。',
    next: '等几秒看是否自动恢复；持续无响应就重启实例。',
  },
  E5001: {
    title: '需要管理员授权启动 TUN',
    what: 'TUN 虚拟网卡需要系统级授权；主界面以普通权限运行，无需重启客户端。',
    next: '进入房间并同意系统授权即可启动 TUN 组网内核；若已拒绝，可在房间页点击「重新授权并连接」。',
  },
  E5002: {
    title: '缺少虚拟网卡组件',
    what: '系统里没有可用的 TUN 驱动，TUN 组网无法建立。',
    next: '重新安装 BinTierControl 以修复虚拟网卡组件；或先改用无 TUN 代理模式。',
  },
  E5003: {
    title: '虚拟网卡名被占用了',
    what: '上一次异常退出留下了同名网卡，新实例无法创建自己的网卡。',
    next: '在系统网络适配器里删除残留网卡，或给实例换一个设备名后重试。',
  },
  B1001: {
    title: '实例正在运行',
    what: '这个操作要求实例先停下来，当前状态不允许直接修改。',
    next: '先停止实例，再执行刚才的操作。',
  },
  B1002: {
    title: '实例没有在运行',
    what: '这个操作只对运行中的实例有效。',
    next: '请先启动实例后重试。',
  },
  B1003: {
    title: '实例已经在运行了',
    what: '重复启动没有意义，当前实例已经在正常工作。',
    next: '直接使用即可；需要重来请先停止再启动。',
  },
  B1004: {
    title: '找不到这个实例',
    what: '实例可能已被删除，或列表还是旧的。',
    next: '刷新列表后重新选择实例。',
  },
  B1005: {
    title: '填写的内容不符合要求',
    what: '提交的参数没有通过前置检查，操作没有执行。',
    next: '按表单里的提示修正后重试。',
  },
  B1007: {
    title: '开机自启没能保存',
    what: '系统注册表写入被拒绝，通常是权限或组策略限制。',
    next: '换用有权限的账户，或手动在「启动」设置里添加 BinTierControl。',
  },
  B1900: {
    title: '内部出了点问题',
    what: '这一步没有按预期完成，但实例状态没有被破坏。',
    next: '重试一次；若持续出现，展开技术细节并导出日志。',
  },
};

const BY_NAME: Record<FaultCodeName, FaultCopy> = {
  kernel_missing: BY_CODE.E1001,
  kernel_not_executable: BY_CODE.E1002,
  kernel_probe_failed: BY_CODE.E1003,
  kernel_checksum_mismatch: BY_CODE.E1004,
  kernel_unsupported: BY_CODE.E1005,
  kernel_download_failed: BY_CODE.E1006,
  launch_failed: BY_CODE.E2001,
  port_conflict: BY_CODE.E2002,
  crash_loop: BY_CODE.E2003,
  subnet_conflict: BY_CODE.E2004,
  config_invalid: BY_CODE.E3001,
  secret_unavailable: BY_CODE.E3002,
  rpc_unreachable: BY_CODE.E4001,
  permission_required: BY_CODE.E5001,
  tun_driver_missing: BY_CODE.E5002,
  tun_name_in_use: BY_CODE.E5003,
};

const FALLBACK: FaultCopy = {
  title: '这个实例遇到了问题',
  what: '操作没有完成，实例可能已经停止或处于异常状态。',
  next: '重试一次；仍不行就展开技术细节，把错误码和日志发给维护者。',
};

/** 按码或按名字取人话文案；两者都认不出时退回通用文案。 */
export function faultCopy(code?: string | null, name?: FaultCodeName | null): FaultCopy {
  if (code && BY_CODE[code]) return BY_CODE[code];
  if (name && BY_NAME[name]) return BY_NAME[name];
  return FALLBACK;
}
