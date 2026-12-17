import { useCallback, useEffect, useRef, useState } from 'react';

import { api, errorCode, errorText } from '../api';
import { HearthIcon } from '../components/HearthIcon';
import { sinceText } from '../format';
import type { CenterBlockedDeviceState, CenterDeviceState } from '../types';

interface Props {
  currentMachineId?: string;
  onLoggedOut?: () => void;
}

/**
 * 已登记设备。
 *
 * 数据来自中心 `devices` 表（账号维度，含离线设备）。当前机器由服务端按
 * machine_id 标记；页面只展示别名/主机名、系统、版本、在线与所在房间，
 * 不展示 machine_id 或任何接入地址。
 */
export function DevicesView({ currentMachineId, onLoggedOut }: Props) {
  const [devices, setDevices] = useState<CenterDeviceState[]>([]);
  const [blocked, setBlocked] = useState<CenterBlockedDeviceState[]>([]);
  const [loading, setLoading] = useState(true);
  const [err, setErr] = useState<string | null>(null);
  const [info, setInfo] = useState<string | null>(null);
  const [editing, setEditing] = useState<string | null>(null);
  const [draft, setDraft] = useState('');
  const [saving, setSaving] = useState(false);
  const [acting, setActing] = useState<string | null>(null);
  const onLoggedOutRef = useRef(onLoggedOut);
  useEffect(() => {
    onLoggedOutRef.current = onLoggedOut;
  }, [onLoggedOut]);

  const load = useCallback(async (quiet = false) => {
    try {
      const [list, blockedList] = await Promise.all([
        api.centerDevices(),
        api.centerBlockedDevices(),
      ]);
      setDevices(list);
      setBlocked(blockedList);
      if (!quiet) setErr(null);
    } catch (e) {
      if (errorCode(e) === 'B1009') {
        onLoggedOutRef.current?.();
        return;
      }
      if (!quiet) setErr(errorText(e));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void load();
    const timer = window.setInterval(() => {
      if (document.visibilityState === 'visible') void load(true);
    }, 15_000);
    const onVisible = () => {
      if (document.visibilityState === 'visible') void load(true);
    };
    document.addEventListener('visibilitychange', onVisible);
    return () => {
      window.clearInterval(timer);
      document.removeEventListener('visibilitychange', onVisible);
    };
  }, [load]);

  function startEdit(device: CenterDeviceState) {
    setEditing(device.key);
    setDraft(device.alias ?? '');
    setErr(null);
    setInfo(null);
  }

  async function saveAlias(device: CenterDeviceState) {
    setSaving(true);
    setErr(null);
    setInfo(null);
    try {
      await api.centerDeviceRename(device.key, draft.trim());
      setEditing(null);
      setInfo(draft.trim() ? '设备名称已更新' : '已恢复默认设备名称');
      await load(true);
    } catch (e) {
      if (errorCode(e) === 'B1009') {
        onLoggedOutRef.current?.();
        return;
      }
      setErr(errorText(e));
    } finally {
      setSaving(false);
    }
  }

  /** 移除或封禁一台非当前设备。封禁前要求输入设备名确认。 */
  async function removeDevice(device: CenterDeviceState, block: boolean) {
    const onlineNote = device.online ? '该设备当前在线，会立即断开。' : '';
    if (block) {
      if (
        !window.confirm(
          `封禁「${device.name}」？封禁后它会立即断开，且无法再连接中心。${onlineNote}`,
        )
      ) {
        return;
      }
      const typed = window.prompt(
        `封禁后需要手动解除才能恢复。请输入设备名称「${device.name}」确认：`,
      );
      if (typed === null) return;
      if (typed.trim() !== device.name) {
        setErr('设备名称不一致，已取消封禁。');
        return;
      }
    } else if (
      !window.confirm(
        `从设备列表移除「${device.name}」？${onlineNote}它会退出所在房间和联系人共享；若仍允许连接中心，下次连接会重新登记。`,
      )
    ) {
      return;
    }
    setActing(device.key);
    setErr(null);
    setInfo(null);
    try {
      await api.centerDeviceRemove(device.key, block);
      setInfo(
        block
          ? `已封禁「${device.name}」，可在页面底部解除封禁。`
          : `已移除「${device.name}」。`,
      );
      await load(true);
    } catch (e) {
      if (errorCode(e) === 'B1009') {
        onLoggedOutRef.current?.();
        return;
      }
      setErr(errorText(e));
    } finally {
      setActing(null);
    }
  }

  /** 解除一台设备的封禁。 */
  async function unblockDevice(item: CenterBlockedDeviceState, name: string) {
    if (!window.confirm(`解除对「${name}」的封禁？设备下次连接中心时会重新登记。`)) {
      return;
    }
    setActing(item.key);
    setErr(null);
    setInfo(null);
    try {
      await api.centerDeviceUnblock(item.key);
      setInfo(`已解除对「${name}」的封禁。`);
      await load(true);
    } catch (e) {
      if (errorCode(e) === 'B1009') {
        onLoggedOutRef.current?.();
        return;
      }
      setErr(errorText(e));
    } finally {
      setActing(null);
    }
  }

  const hasSelf = devices.some(
    (device) => device.is_self || device.key === currentMachineId,
  );

  const onlineCount = devices.filter((device) => device.online).length;

  const offlineCount = Math.max(0, devices.length - onlineCount);

  return (
    <main className="hearth-page hearth-simple-page hearth-devices-page gm-page gm-devices-page">
      {err && (
        <div className="hearth-inline-notice is-error has-action">
          <span>{err}</span>
          <button className="hearth-soft-button" type="button" onClick={() => void load()}>
            重试
          </button>
        </div>
      )}
      {info && <div className="hearth-inline-notice is-info">{info}</div>}

      <header className="gm-page-head">
        <div>
          <h1>设备</h1>
          <p>查看已登记设备、在线状态与房间配置同步结果。</p>
        </div>
        <div className="gm-head-actions">
          <button
            className="hearth-soft-button"
            type="button"
            disabled={loading}
            onClick={() => void load()}
          >
            <HearthIcon name="refresh" size={17} />
            刷新状态
          </button>
        </div>
      </header>

      <div className="gm-stat-row gm-device-stats">
        <article className="gm-card gm-stat-card">
          <span className="gm-icon-tile">
            <HearthIcon name="device" size={23} />
          </span>
          <div>
            <div className="gm-stat-line">
              <strong>{devices.length}</strong>
              <span>台</span>
            </div>
            <p>已登记设备</p>
            <small>当前设备已包含在内</small>
          </div>
        </article>
        <article className="gm-card gm-stat-card">
          <span className="gm-icon-tile is-purple">
            <HearthIcon name="wifi" size={23} />
          </span>
          <div>
            <div className="gm-stat-line">
              <strong>{onlineCount}</strong>
              <span>台</span>
            </div>
            <p>在线设备</p>
            <small>可接收中心配置同步</small>
          </div>
        </article>
        <article className="gm-card gm-stat-card">
          <span className="gm-icon-tile is-muted">
            <HearthIcon name="clock" size={23} />
          </span>
          <div>
            <div className="gm-stat-line">
              <strong>{offlineCount}</strong>
              <span>台</span>
            </div>
            <p>离线设备</p>
            <small>保留登记记录与同步结果</small>
          </div>
        </article>
      </div>

      <div className="gm-devices-layout">
        <section className="gm-card gm-device-list-card">
          <div className="gm-card-head">
            <div>
              <h2>设备列表</h2>
              <p>当前账号已登记的客户端设备</p>
            </div>
            <span className="gm-badge">{devices.length} 台</span>
          </div>

          {loading && devices.length === 0 && (
            <div className="gm-empty-state">
              <div>
                <strong>正在读取设备…</strong>
              </div>
            </div>
          )}

          {!loading && devices.length === 0 && (
            <div className="gm-empty-state">
              <span className="gm-icon-tile">
                <HearthIcon name="device" size={21} />
              </span>
              <div>
                <strong>暂无已登记设备</strong>
                <p>本机首次连接中心后会自动出现在这里；重装或换机也会新增一条设备记录。</p>
              </div>
            </div>
          )}

          {!loading && devices.length > 0 && !hasSelf && (
            <div className="hearth-inline-notice is-info compact">
              当前设备尚未登记到中心。连接一次组网后，将显示在设备列表。
            </div>
          )}

          <div className="gm-device-list">
            {devices.map((device, index) => {
              const isSelf = device.is_self || device.key === currentMachineId;
              return (
                <article
                  className={`gm-device-item hearth-device-row${isSelf ? ' is-self' : ''}`}
                  key={device.key}
                >
                  <div className="gm-device-head">
                    <span
                      className={`gm-device-glyph tone-${index % 3} hearth-device-illustration`}
                    >
                      <HearthIcon name="device" size={24} />
                    </span>
                    <div className="gm-device-copy hearth-device-copy">
                      <div className="gm-device-title hearth-device-title">
                        <strong>{device.name}</strong>
                        {isSelf && (
                          <span className="gm-badge is-blue">
                            <i aria-hidden="true" />
                            当前设备
                          </span>
                        )}
                        <span className={`gm-badge${device.online ? ' is-blue' : ''}`}>
                          {device.online ? '在线' : '离线'}
                        </span>
                      </div>
                      <p className="gm-device-meta">
                        {[device.os, device.version ? `EasyTier ${device.version}` : null]
                          .filter(Boolean)
                          .join(' · ') || '尚未上报系统信息'}
                        {!device.online && (
                          <>
                            {' · '}
                            {device.last_seen_time
                              ? `最后在线 ${sinceText(device.last_seen_time)}`
                              : '没有最后在线时间'}
                          </>
                        )}
                      </p>
                    </div>
                    <div className="gm-device-actions">
                      {editing !== device.key && (
                        <button
                          className="hearth-soft-button hearth-button-compact"
                          type="button"
                          onClick={() => startEdit(device)}
                        >
                          重命名
                        </button>
                      )}
                      {!isSelf && (
                        <>
                          <button
                            className="hearth-soft-button hearth-button-compact"
                            type="button"
                            disabled={acting === device.key}
                            onClick={() => void removeDevice(device, false)}
                          >
                            {acting === device.key ? '处理中…' : '移除'}
                          </button>
                          <button
                            className="gm-quiet-button is-danger"
                            type="button"
                            disabled={acting === device.key}
                            onClick={() => void removeDevice(device, true)}
                          >
                            封禁
                          </button>
                        </>
                      )}
                    </div>
                  </div>

                  {isSelf && (
                    <span className="gm-protected-note hearth-protected-chip">
                      <HearthIcon name="shield" size={15} />
                      当前设备不可移除或封禁
                    </span>
                  )}

                  {editing === device.key && (
                    <form
                      className="gm-device-rename hearth-device-rename"
                      onSubmit={(event) => {
                        event.preventDefault();
                        void saveAlias(device);
                      }}
                    >
                      <label>
                        <span>设备名称</span>
                        <input
                          value={draft}
                          onChange={(event) => setDraft(event.target.value)}
                          placeholder={device.hostname ?? '留空恢复默认名称'}
                          maxLength={64}
                          autoFocus
                        />
                      </label>
                      <button
                        className="hearth-button hearth-button-compact"
                        type="submit"
                        disabled={saving}
                      >
                        {saving ? '保存中…' : '保存'}
                      </button>
                      <button
                        className="hearth-soft-button hearth-button-compact"
                        type="button"
                        disabled={saving}
                        onClick={() => setEditing(null)}
                      >
                        取消
                      </button>
                    </form>
                  )}
                  {editing === device.key && (
                    <p className="gm-inline-note">
                      名称只影响这里的展示，不改变房间内的成员显示名。
                    </p>
                  )}

                  <div className="gm-device-foot">
                    <div className="gm-device-rooms hearth-device-rooms">
                      {device.rooms.length === 0 ? (
                        <span className="gm-inline-note">尚未加入房间。</span>
                      ) : (
                        device.rooms.map((room) => (
                          <span
                            className={`gm-room-chip${
                              room.kind === 'shared' ? ' is-shared' : ''
                            }`}
                            key={`${room.kind}:${room.network_id}`}
                          >
                            <HearthIcon name="rooms" size={14} />
                            <span>{room.display_name}</span>
                            {room.kind === 'shared' && <small>共享</small>}
                          </span>
                        ))
                      )}
                    </div>
                  </div>
                </article>
              );
            })}
          </div>

          {blocked.length > 0 && (
            <section className="gm-blocked-section hearth-blocked-list">
              <div className="gm-card-head">
                <div>
                  <h3>已封禁设备</h3>
                  <p>封禁的设备无法重新连接中心；解除后会在下次连接时重新登记。</p>
                </div>
                <span className="gm-badge is-red">{blocked.length} 台</span>
              </div>
              <div className="gm-blocked-list">
                {blocked.map((item) => {
                  const name = item.hostname || '未命名设备';
                  return (
                    <div className="gm-blocked-row hearth-blocked-row" key={item.key}>
                      <div>
                        <strong>{name}</strong>
                        <span>
                          封禁于 {sinceText(item.blocked_time)} · 尝试连接{' '}
                          {item.attempt_count} 次
                          {item.last_attempt_time
                            ? ` · 最近 ${sinceText(item.last_attempt_time)}`
                            : ''}
                        </span>
                      </div>
                      <button
                        className="hearth-soft-button hearth-button-compact"
                        type="button"
                        disabled={acting === item.key}
                        onClick={() => void unblockDevice(item, name)}
                      >
                        {acting === item.key ? '处理中…' : '解除封禁'}
                      </button>
                    </div>
                  );
                })}
              </div>
            </section>
          )}
        </section>

        <aside className="gm-guard-card">
          <div className="gm-guard-art" aria-hidden="true">
            <span className="gm-guard-ring one" />
            <span className="gm-guard-ring two" />
            <span className="gm-guard-shield">
              <HearthIcon name="shield" size={32} />
            </span>
            <i className="gm-guard-dot one" />
            <i className="gm-guard-dot two" />
            <i className="gm-guard-dot three" />
          </div>
          <span className="gm-eyebrow">当前设备保护</span>
          <h2>当前设备受保护。</h2>
          <p>
            为避免误操作，正在使用的设备不能执行移除或封禁。如需变更，请使用其他已登记设备或联系中心管理员。
          </p>
          <div className="gm-guard-facts">
            <div>
              <span>连接参数</span>
              <strong>仅由后台使用</strong>
            </div>
            <div>
              <span>配置来源</span>
              <strong>仅使用中心下发</strong>
            </div>
          </div>
        </aside>
      </div>
    </main>
  );
}
