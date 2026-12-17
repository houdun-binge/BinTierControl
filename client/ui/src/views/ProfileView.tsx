import { useCallback, useEffect, useRef, useState } from 'react';

import { api, errorCode, errorText } from '../api';
import { HearthIcon } from '../components/HearthIcon';
import type { CenterProfileState } from '../types';

interface Props {
  onLoggedOut: () => void;
  onOpenSettings: () => void;
}

function formatTimestamp(ts: number | null | undefined): string {
  if (ts == null) return '';
  const date = new Date(ts * 1000);
  if (Number.isNaN(date.getTime())) return '';
  return date.toLocaleString('zh-CN', {
    year: 'numeric',
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
    hour12: false,
  });
}

function formatBps(value: number): string {
  if (value >= 1_000_000_000) return `${(value / 1_000_000_000).toFixed(1)} Gbps`;
  if (value >= 1_000_000) return `${(value / 1_000_000).toFixed(0)} Mbps`;
  if (value >= 1_000) return `${(value / 1_000).toFixed(0)} Kbps`;
  return `${value} bps`;
}

function formatBytes(value: number): string {
  if (value >= 1024 ** 3) return `${(value / 1024 ** 3).toFixed(1)} GiB`;
  if (value >= 1024 ** 2) return `${(value / 1024 ** 2).toFixed(0)} MiB`;
  if (value >= 1024) return `${(value / 1024).toFixed(0)} KiB`;
  return `${value} B`;
}

function quotaPeriodLabel(period: string | null | undefined): string {
  if (period === 'daily') return '每日';
  if (period === 'monthly') return '每月';
  return '';
}

export function ProfileView({ onLoggedOut, onOpenSettings }: Props) {
  const [profile, setProfile] = useState<CenterProfileState | null>(null);
  const [loading, setLoading] = useState(true);
  const [err, setErr] = useState<string | null>(null);
  const onLoggedOutRef = useRef(onLoggedOut);
  useEffect(() => {
    onLoggedOutRef.current = onLoggedOut;
  }, [onLoggedOut]);

  const load = useCallback(async () => {
    setLoading(true);
    try {
      setProfile(await api.centerProfile());
      setErr(null);
    } catch (e) {
      if (errorCode(e) === 'B1009') {
        onLoggedOutRef.current();
        return;
      }
      setErr(errorText(e));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  if (!profile && loading) {
    return (
      <main className="gm-page gm-profile-page">
        <header className="gm-page-head">
          <div>
            <span className="gm-eyebrow">账号中心</span>
            <h1>个人资料</h1>
            <p>正在读取账号资料与等级权益…</p>
          </div>
        </header>
        <div className="gm-card gm-profile-loading" role="status">
          <span className="gm-login-checking" aria-hidden="true">
            <span />
            <span />
            <span />
          </span>
          <span>正在同步中心资料</span>
        </div>
      </main>
    );
  }

  if (!profile) {
    return (
      <main className="gm-page gm-profile-page">
        <header className="gm-page-head">
          <div>
            <span className="gm-eyebrow">账号中心</span>
            <h1>个人资料</h1>
            <p>查看账号身份、等级权益与可用服务器组。</p>
          </div>
        </header>
        <div className="gm-card gm-profile-error" role="alert">
          <span>{err ?? '个人资料暂时不可用'}</span>
          <button className="hearth-soft-button" type="button" onClick={() => void load()}>
            重新加载
          </button>
        </div>
      </main>
    );
  }

  const tierExpiry = formatTimestamp(profile.tier_expires_at);
  const limitSource =
    profile.room_limit_source === 'user' ? '管理员单独设置' : '由当前等级决定';
  const rateRows = [
    profile.tier.upload_bps != null
      ? { label: '上行速率上限', value: formatBps(profile.tier.upload_bps) }
      : null,
    profile.tier.download_bps != null
      ? { label: '下行速率上限', value: formatBps(profile.tier.download_bps) }
      : null,
    profile.tier.quota_bytes != null
      ? {
          label: `${quotaPeriodLabel(profile.tier.quota_period) || '周期'}流量额度`,
          value: formatBytes(profile.tier.quota_bytes),
        }
      : null,
  ].filter((item): item is { label: string; value: string } => item !== null);

  return (
    <main className="gm-page gm-profile-page">
      {err && (
        <div className="hearth-inline-notice is-error has-action">
          <span>{err}</span>
          <button className="hearth-soft-button" type="button" onClick={() => void load()}>
            重试
          </button>
        </div>
      )}

      <header className="gm-page-head">
        <div>
          <span className="gm-eyebrow">账号中心</span>
          <h1>个人资料</h1>
          <p>账号身份、等级权益与服务器组可用范围由中心统一维护。</p>
        </div>
        <div className="gm-head-actions">
          <button
            className="hearth-soft-button"
            type="button"
            disabled={loading}
            onClick={() => void load()}
          >
            <HearthIcon name="refresh" size={17} />
            刷新资料
          </button>
          <button className="hearth-button" type="button" onClick={onOpenSettings}>
            <HearthIcon name="shield" size={17} />
            账户与安全设置
          </button>
        </div>
      </header>

      <section className="gm-card gm-profile-hero">
        <div className="gm-profile-avatar" aria-hidden="true">
          {profile.username.slice(0, 1) || '—'}
        </div>
        <div className="gm-profile-identity">
          <div className="gm-profile-name-row">
            <h2>{profile.username || '未命名账号'}</h2>
            <span className={`gm-profile-role${profile.is_admin ? ' is-admin' : ''}`}>
              {profile.is_admin ? '管理员账号' : '普通账号'}
            </span>
          </div>
          <p>
            注册时间：{profile.registered_at ? profile.registered_at : '中心未记录'}
          </p>
        </div>
        <div className="gm-profile-tier-chip">
          <span>当前等级</span>
          <strong>{profile.tier.name}</strong>
          {tierExpiry && <small>有效至 {tierExpiry}</small>}
        </div>
      </section>

      <div className="gm-stat-row gm-profile-stats">
        <article className="gm-card gm-stat-card">
          <span className="gm-icon-tile">
            <HearthIcon name="rooms" size={23} />
          </span>
          <div>
            <div className="gm-stat-line">
              <strong>{profile.owned_rooms}</strong>
              <span>个</span>
            </div>
            <p>已创建房间</p>
            <small>仅统计本人拥有的房间</small>
          </div>
        </article>
        <article className="gm-card gm-stat-card">
          <span className="gm-icon-tile is-purple">
            <HearthIcon name="shield" size={23} />
          </span>
          <div>
            <div className="gm-stat-line">
              <strong>{profile.effective_max_owned_rooms}</strong>
              <span>个</span>
            </div>
            <p>房间创建上限</p>
            <small>{limitSource}</small>
          </div>
        </article>
        <article className="gm-card gm-stat-card">
          <span className="gm-icon-tile is-muted">
            <HearthIcon name="spark" size={23} />
          </span>
          <div>
            <div className="gm-stat-line">
              <strong>{profile.room_remaining}</strong>
              <span>个</span>
            </div>
            <p>剩余可创建</p>
            <small>上限变更后按最新权益计算</small>
          </div>
        </article>
      </div>

      <div className="gm-settings-grid gm-profile-grid">
        <section className="gm-card gm-settings-card">
          <div className="gm-card-head">
            <div>
              <span className="gm-eyebrow">等级权益</span>
              <h2>{profile.tier.name}</h2>
              <p>{profile.tier.description || '当前账号由中心默认等级管理。'}</p>
            </div>
            <span className="gm-icon-tile">
              <HearthIcon name="shield" size={22} />
            </span>
          </div>
          <dl className="gm-profile-benefits">
            <div>
              <dt>单房成员上限</dt>
              <dd>{profile.tier.max_room_members} 人</dd>
            </div>
            <div>
              <dt>服务器组范围</dt>
              <dd>
                {profile.tier.allow_all_server_groups
                  ? '全部可用服务器组'
                  : profile.server_groups.length
                    ? `${profile.server_groups.length} 个指定服务器组`
                    : '当前未授权服务器组'}
              </dd>
            </div>
            <div>
              <dt>等级有效期</dt>
              <dd>{tierExpiry || '由中心管理员长期分配'}</dd>
            </div>
            {rateRows.map((row) => (
              <div key={row.label}>
                <dt>{row.label}</dt>
                <dd>{row.value}</dd>
              </div>
            ))}
            {rateRows.length === 0 && (
              <div>
                <dt>速率与流量</dt>
                <dd>无附加额度限制</dd>
              </div>
            )}
          </dl>
          <p className="gm-profile-note">
            等级由中心管理员调整。限时等级到期后会自动恢复为普通等级，已有房间与绑定不会被删除。
          </p>
        </section>

        <section className="gm-card gm-settings-card">
          <div className="gm-card-head">
            <div>
              <span className="gm-eyebrow">组网范围</span>
              <h2>可用服务器组</h2>
              <p>创建或加入房间时，只能选择当前等级授权且可用的服务器组。</p>
            </div>
            <span className="gm-icon-tile is-purple">
              <HearthIcon name="server" size={22} />
            </span>
          </div>
          {profile.server_groups.length === 0 ? (
            <div className="gm-profile-empty">
              <HearthIcon name="server" size={22} />
              <span>当前等级尚未授权可用服务器组，请联系中心管理员。</span>
            </div>
          ) : (
            <ul className="gm-profile-groups">
              {profile.server_groups.map((group) => (
                <li key={group.group_id}>
                  <span className="gm-profile-group-icon">
                    <HearthIcon name="server" size={19} />
                  </span>
                  <span className="gm-profile-group-copy">
                    <strong>{group.name}</strong>
                    <small>{group.description || '中心托管服务器组'}</small>
                  </span>
                  <span className={`gm-profile-group-state${group.available ? '' : ' is-off'}`}>
                    {group.available ? `${group.enabled_node_count} 个节点可用` : '暂不可用'}
                  </span>
                </li>
              ))}
            </ul>
          )}
        </section>
      </div>
    </main>
  );
}
