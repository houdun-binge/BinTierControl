import { useCallback, useEffect, useMemo, useRef, useState } from 'react';

import { api, errorCode, errorText } from '../api';
import { copyText } from '../clipboard';
import {
  SERVICE_KIND_META,
  SERVICE_KIND_ORDER,
  serviceKindMeta,
} from '../serviceKinds';
import { HearthIcon } from './HearthIcon';
import type {
  CenterRoomState,
  CenterServiceInputState,
  CenterServiceState,
  ServiceKind,
} from '../types';

interface Props {
  /** 当前账号可见的房间；只有自己创建的房间可以添加服务。 */
  rooms: CenterRoomState[];
  connected: boolean;
  /** 操作成功后的提示（由组网页的 banner 展示）。 */
  onNotice: (text: string) => void;
  /** 会话失效时交回组网页处理（重新登录）。 */
  onLoggedOut?: () => void;
}

interface ServiceForm {
  name: string;
  kind: ServiceKind;
  networkId: string;
  host: string;
  port: string;
  username: string;
  note: string;
}

const EMPTY_FORM: ServiceForm = {
  name: '',
  kind: 'http',
  networkId: '',
  host: '',
  port: '80',
  username: '',
  note: '',
};

function addressOf(service: CenterServiceState): string {
  return service.port > 0 ? `${service.host}:${service.port}` : service.host;
}

/**
 * 房间页的服务入口。
 *
 * 服务入口仅保存虚拟网络内的主机名或 IPv4 访问参数：绑定自己创建的
 * 房间，不修改内核配置、不代理流量。房间未加入或组网未连接时只允许复制地址。
 */
export function ServiceShortcuts({ rooms, connected, onNotice, onLoggedOut }: Props) {
  const [services, setServices] = useState<CenterServiceState[]>([]);
  const [loading, setLoading] = useState(true);
  const [err, setErr] = useState<string | null>(null);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [editing, setEditing] = useState<CenterServiceState | 'new' | null>(null);
  const [form, setForm] = useState<ServiceForm>(EMPTY_FORM);
  const [saving, setSaving] = useState(false);
  const [formErr, setFormErr] = useState<string | null>(null);

  const ownRooms = useMemo(() => rooms.filter((r) => !r.shared), [rooms]);
  // 父组件的回调每次渲染都会换身份；用 ref 固定，避免反复重新拉取服务。
  const onLoggedOutRef = useRef(onLoggedOut);
  useEffect(() => {
    onLoggedOutRef.current = onLoggedOut;
  }, [onLoggedOut]);

  const load = useCallback(async () => {
    setLoading(true);
    try {
      setServices(await api.centerServices());
      setErr(null);
    } catch (e) {
      if (errorCode(e) === 'B1009') {
        onLoggedOutRef.current?.();
      } else {
        setErr(errorText(e));
      }
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  function openNew() {
    setEditing('new');
    setForm({
      ...EMPTY_FORM,
      networkId: ownRooms[0]?.network_id ?? '',
    });
    setFormErr(null);
    setErr(null);
  }

  function openEdit(service: CenterServiceState) {
    const roomExists = ownRooms.some((r) => r.network_id === service.network_id);
    setEditing(service);
    setForm({
      name: service.name,
      kind: service.kind,
      networkId: roomExists
        ? service.network_id
        : (ownRooms[0]?.network_id ?? ''),
      host: service.host,
      port: String(service.port),
      username: service.username,
      note: service.note,
    });
    setFormErr(null);
    setErr(null);
  }

  function changeKind(kind: ServiceKind) {
    setForm((f) => {
      const prevDefault = SERVICE_KIND_META[f.kind].defaultPort;
      const nextDefault = SERVICE_KIND_META[kind].defaultPort;
      const port =
        f.port === '' || Number(f.port) === prevDefault
          ? String(nextDefault)
          : f.port;
      return { ...f, kind, port };
    });
  }

  async function save() {
    const name = form.name.trim();
    const host = form.host.trim();
    const port = Number(form.port) || 0;
    if (!form.networkId) {
      setFormErr('请选择服务所在的房间');
      return;
    }
    if (!name) {
      setFormErr('服务名不能为空');
      return;
    }
    if (!host) {
      setFormErr('请填写虚拟网地址或主机名');
      return;
    }
    if (form.kind !== 'custom' && (port <= 0 || port > 65535)) {
      setFormErr('端口需在 1 到 65535 之间');
      return;
    }
    const input: CenterServiceInputState = {
      networkId: form.networkId,
      name,
      kind: form.kind,
      host,
      port,
      username: form.username.trim(),
      note: form.note.trim(),
    };
    setSaving(true);
    setFormErr(null);
    try {
      if (editing === 'new') {
        const created = await api.centerServiceCreate(input);
        setServices((list) => [created, ...list]);
        onNotice(`已添加服务「${created.name}」`);
      } else if (editing) {
        const updated = await api.centerServiceUpdate(editing.id, input);
        setServices((list) =>
          list.map((s) => (s.id === updated.id ? updated : s)),
        );
        onNotice(`已更新服务「${updated.name}」`);
      }
      setEditing(null);
    } catch (e) {
      if (errorCode(e) === 'B1009') {
        setEditing(null);
        onLoggedOut?.();
      } else {
        setFormErr(errorText(e));
      }
    } finally {
      setSaving(false);
    }
  }

  async function open(service: CenterServiceState) {
    setBusyId(service.id);
    setErr(null);
    try {
      onNotice(await api.centerServiceOpen(service.id));
    } catch (e) {
      setErr(errorText(e));
    } finally {
      setBusyId(null);
    }
  }

  async function copy(service: CenterServiceState) {
    setBusyId(service.id);
    setErr(null);
    try {
      await copyText(await api.centerServiceCopy(service.id));
      onNotice(`已复制「${service.name}」的地址`);
    } catch (e) {
      setErr(errorText(e));
    } finally {
      setBusyId(null);
    }
  }

  async function remove(service: CenterServiceState) {
    if (!window.confirm(`删除服务入口「${service.name}」？\n\n此操作仅删除入口记录，不影响房间与网络配置。`)) {
      return;
    }
    setBusyId(service.id);
    setErr(null);
    try {
      await api.centerServiceDelete(service.id);
      setServices((list) => list.filter((s) => s.id !== service.id));
      onNotice(`已删除「${service.name}」`);
    } catch (e) {
      setErr(errorText(e));
    } finally {
      setBusyId(null);
    }
  }

  return (
    <section className="card gm-card hearth-panel hearth-service-panel services-card service-shortcuts-card">
      <div className="gm-card-head gm-service-head">
        <div className="gm-section-title">
          <span className="gm-icon-tile is-purple">
            <HearthIcon name="link" size={21} />
          </span>
          <div>
            <h2>服务入口</h2>
          </div>
        </div>
        <div className="services-head-actions">
          <button
            className="gm-quiet-button"
            type="button"
            disabled={loading}
            onClick={() => void load()}
          >
            刷新
          </button>
          <button
            className="hearth-button hearth-button-compact"
            type="button"
            disabled={ownRooms.length === 0}
            onClick={openNew}
          >
            添加服务
          </button>
        </div>
      </div>
      <p className="gm-service-note">
        仅保存虚拟网络内的主机名或 IPv4 访问参数，不修改内核配置、不代理流量。房间已加入且组网运行时可直接打开，否则仅可复制地址。
      </p>

      {ownRooms.length === 0 && (
        <p className="gm-service-hint">需先创建当前账号自己的房间，才能添加服务入口。</p>
      )}
      {err && (
        <div className="hearth-inline-notice is-error" role="alert">
          <span>{err}</span>
        </div>
      )}

      {loading && services.length === 0 ? (
        <div className="gm-empty-state gm-service-empty">
          <span className="gm-icon-tile">
            <HearthIcon name="refresh" size={20} />
          </span>
          <div>
            <strong>正在读取服务入口…</strong>
            <p>正在同步当前账号保存的虚拟网络服务。</p>
          </div>
        </div>
      ) : services.length === 0 ? (
        <div className="gm-empty-state gm-service-empty">
          <span className="gm-icon-tile is-purple">
            <HearthIcon name="link" size={20} />
          </span>
          <div>
            <strong>尚未配置服务入口</strong>
            <p>添加后，可在房间已加入且组网运行时打开。</p>
          </div>
        </div>
      ) : (
        <div className="svc-grid">
          {services.map((service) => {
            const meta = serviceKindMeta(service.kind);
            const room = rooms.find((r) => r.network_id === service.network_id);
            const roomLabel = room?.display_name ?? service.room_name ?? '房间已删除';
            const ready = connected && room?.joined === true;
            const openTitle = !room
              ? '房间已删除，只能复制地址'
              : !room.joined
                ? '先加入房间再打开'
                : !connected
                  ? '组网未连接，先连接组网'
                  : meta.hint;
            return (
              <article
                className={`svc-card${room ? '' : ' is-orphan'}`}
                key={service.id}
              >
                <div className="svc-head">
                  <span className={`svc-kind kind-${service.kind}`}>{meta.label}</span>
                  <h3>{service.name}</h3>
                </div>
                <div className="svc-address mono" title={addressOf(service)}>
                  {addressOf(service)}
                </div>
                <div className="svc-meta">
                  <span className={`svc-dot${ready ? ' is-on' : ''}`} />
                  <span className="dim small">
                    经 {roomLabel}
                    {!room ? ' · 已删除' : !room.joined ? ' · 未加入' : !connected ? ' · 组网未连接' : ''}
                  </span>
                </div>
                {service.note && <p className="svc-note dim small">{service.note}</p>}
                <div className="svc-actions">
                  {service.kind !== 'custom' && (
                    <button
                      className="gm-quiet-button gm-service-open"
                      type="button"
                      disabled={busyId === service.id || !ready}
                      title={openTitle}
                      onClick={() => void open(service)}
                    >
                      打开
                    </button>
                  )}
                  <button
                    className="gm-quiet-button"
                    type="button"
                    disabled={busyId === service.id}
                    onClick={() => void copy(service)}
                  >
                    复制
                  </button>
                  <button
                    className="gm-quiet-button"
                    type="button"
                    onClick={() => openEdit(service)}
                  >
                    编辑
                  </button>
                  <button
                    className="gm-quiet-button is-danger"
                    type="button"
                    disabled={busyId === service.id}
                    onClick={() => void remove(service)}
                  >
                    删除
                  </button>
                </div>
              </article>
            );
          })}
        </div>
      )}

      {editing && (
        <div className="modal-backdrop" onClick={() => setEditing(null)}>
          <div
            className="modal modal-wide gm-service-modal"
            role="dialog"
            aria-modal="true"
            aria-labelledby="service-modal-title"
            onClick={(e) => e.stopPropagation()}
          >
            <header className="modal-head">
              <div>
                <h2 id="service-modal-title">
                  {editing === 'new' ? '添加服务入口' : `编辑「${editing.name}」`}
                </h2>
                <p className="modal-sub">配置虚拟网络内的访问入口，不修改内核或代理流量。</p>
              </div>
              <button
                className="gm-quiet-button"
                type="button"
                disabled={saving}
                onClick={() => setEditing(null)}
              >
                关闭
              </button>
            </header>
            <div className="modal-body">
              {formErr && (
                <div className="hearth-inline-notice is-error" role="alert">
                  <span>{formErr}</span>
                </div>
              )}
              {editing !== 'new' &&
                !ownRooms.some((r) => r.network_id === editing.network_id) && (
                  <p className="gm-service-hint">原房间已删除，请重新选择一个房间。</p>
                )}
              <div className="form-grid">
                <label className="field">
                  <span>名称</span>
                  <input
                    value={form.name}
                    maxLength={64}
                    autoFocus
                    placeholder="例如：NAS 管理页"
                    onChange={(e) => setForm({ ...form, name: e.target.value })}
                  />
                </label>
                <label className="field">
                  <span>类型</span>
                  <select
                    value={form.kind}
                    onChange={(e) => changeKind(e.target.value as ServiceKind)}
                  >
                    {SERVICE_KIND_ORDER.map((kind) => (
                      <option key={kind} value={kind}>
                        {SERVICE_KIND_META[kind].label}
                      </option>
                    ))}
                  </select>
                </label>
                <label className="field">
                  <span>所在房间</span>
                  <select
                    value={form.networkId}
                    onChange={(e) => setForm({ ...form, networkId: e.target.value })}
                  >
                    {ownRooms.length === 0 && <option value="">没有可用的房间</option>}
                    {ownRooms.map((room) => (
                      <option key={room.network_id} value={room.network_id}>
                        {room.display_name}
                      </option>
                    ))}
                  </select>
                </label>
                <label className="field">
                  <span>地址</span>
                  <input
                    value={form.host}
                    maxLength={253}
                    placeholder="10.144.1.5 或 nas.home"
                    onChange={(e) => setForm({ ...form, host: e.target.value })}
                  />
                </label>
                <label className="field">
                  <span>端口</span>
                  <input
                    value={form.port}
                    inputMode="numeric"
                    placeholder={String(SERVICE_KIND_META[form.kind].defaultPort)}
                    onChange={(e) => setForm({ ...form, port: e.target.value })}
                  />
                </label>
                <label className="field">
                  <span>用户名（SSH / RDP，可空）</span>
                  <input
                    value={form.username}
                    maxLength={64}
                    autoComplete="off"
                    spellCheck={false}
                    onChange={(e) => setForm({ ...form, username: e.target.value })}
                  />
                </label>
                <label className="field field-wide">
                  <span>备注（可空）</span>
                  <input
                    value={form.note}
                    maxLength={200}
                    placeholder="这个服务是做什么的"
                    onChange={(e) => setForm({ ...form, note: e.target.value })}
                  />
                </label>
              </div>
              <p className="dim small">
                {SERVICE_KIND_META[form.kind].hint}。地址只接受主机名或 IPv4，不填写服务器地址。
              </p>
            </div>
            <div className="modal-foot">
              <button
                className="gm-quiet-button"
                type="button"
                disabled={saving}
                onClick={() => setEditing(null)}
              >
                取消
              </button>
              <button
                className="hearth-button hearth-button-compact"
                type="button"
                disabled={saving || !form.name.trim() || !form.host.trim()}
                onClick={() => void save()}
              >
                {saving ? '保存中…' : '保存'}
              </button>
            </div>
          </div>
        </div>
      )}
    </section>
  );
}
