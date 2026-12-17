import { useEffect, useMemo, useRef, useState } from 'react';
import uPlot from 'uplot';
import 'uplot/dist/uPlot.min.css';

import { api, errorText } from '../api';
import { formatBps, formatMs } from '../format';
import { HearthIcon } from './HearthIcon';
import type {
  CenterHistoryPointState,
  CenterHistoryState,
  CenterRoomState,
} from '../types';

/**
 * canvas 只接受具体颜色值，`var(--x)` 会被丢弃并回落到黑色。
 * 与 `TrafficChart` 里的同名逻辑一致，这里单独留一份是因为只有两处用。
 */
function cssVar(name: string, fallback: string): string {
  if (typeof window === 'undefined') return fallback;
  const v = getComputedStyle(document.documentElement).getPropertyValue(name).trim();
  return v || fallback;
}

/** 两个采样点间隔超过它就在图上断开。采样间隔是 30 秒，超过 45 秒说明中间漏采了。 */
const GAP_BREAK_MS = 45_000;
const PLOT_HEIGHT = 168;
const PLOT_FONT =
  '12px "Cascadia Mono", ui-monospace, SFMono-Regular, Menlo, Consolas, monospace';

const RANGE_OPTIONS = [
  { hours: 1, label: '1 小时' },
  { hours: 6, label: '6 小时' },
  { hours: 24, label: '24 小时' },
];

function timeLabel(atMs: number, hours: number): string {
  const d = new Date(atMs);
  const p = (n: number) => String(n).padStart(2, '0');
  const clock = `${p(d.getHours())}:${p(d.getMinutes())}`;
  if (hours <= 1) return clock;
  return `${p(d.getMonth() + 1)}-${p(d.getDate())} ${clock}`;
}

function lastDefined(
  points: CenterHistoryPointState[],
  pick: (p: CenterHistoryPointState) => number | undefined,
): number | undefined {
  for (let i = points.length - 1; i >= 0; i -= 1) {
    const v = pick(points[i]);
    if (v !== undefined && Number.isFinite(v)) return v;
  }
  return undefined;
}

/** 单个指标的历史曲线。挂载时建 uPlot，数据更新走 setData。 */
function HistoryPlot({
  points,
  kind,
  hours,
  themeKey,
}: {
  points: CenterHistoryPointState[];
  kind: 'latency' | 'traffic';
  hours: number;
  themeKey: 'light' | 'dark';
}) {
  const hostRef = useRef<HTMLDivElement | null>(null);
  const plotRef = useRef<uPlot | null>(null);

  const data = useMemo<uPlot.AlignedData>(() => {
    const xs: number[] = [];
    const values: (number | null)[] = [];
    const second: (number | null)[] = [];
    const push = (atMs: number, main: number | null, tx: number | null) => {
      xs.push(Math.floor(atMs / 1000));
      values.push(main);
      second.push(tx);
    };
    points.forEach((p, i) => {
      // uPlot 只认 null，不认缺失的时间戳：采样中断时补两个空点，
      // 曲线才会真的断开，而不是把中断前后连成一条直线。
      if (i > 0 && p.at_ms - points[i - 1].at_ms > GAP_BREAK_MS) {
        const from = Math.floor((points[i - 1].at_ms + 1_000) / 1000) * 1000;
        const to = Math.floor((p.at_ms - 1_000) / 1000) * 1000;
        if (to > from) {
          push(from, null, null);
          push(to, null, null);
        }
      }
      push(
        p.at_ms,
        kind === 'latency' ? (p.latency_ms ?? null) : (p.rx_bps ?? null),
        kind === 'latency' ? null : (p.tx_bps ?? null),
      );
    });
    return [xs, values, second] as uPlot.AlignedData;
  }, [points, kind]);

  useEffect(() => {
    const host = hostRef.current;
    if (!host) return;
    const axisColor = cssVar('--gm-ink-3', '#626b76');
    const gridColor = cssVar('--gm-outline', '#e1e6ee');
    const mainColor = cssVar('--gm-primary', '#0b57d0');
    const mainFill = cssVar('--gm-chart-primary-fill', 'rgba(11,87,208,0.13)');
    const txColor = cssVar('--gm-purple', '#6f42c8');
    const txFill = cssVar('--gm-chart-purple-fill', 'rgba(111,66,200,0.13)');

    const series: uPlot.Series[] =
      kind === 'latency'
        ? [{}, { label: '延迟', stroke: mainColor, width: 1.5, fill: mainFill }]
        : [
            {},
            { label: '接收', stroke: mainColor, width: 1.5, fill: mainFill },
            { label: '发送', stroke: txColor, width: 1.5, fill: txFill },
          ];

    const opts: uPlot.Options = {
      width: host.clientWidth || 640,
      height: PLOT_HEIGHT,
      padding: [10, 10, 6, 6],
      cursor: { drag: { x: false, y: false } },
      legend: { show: false },
      scales: {
        x: { time: true },
        y: {
          range: (_u, _min, max) => [
            0,
            max > 0 ? max * (kind === 'latency' ? 1.3 : 1.15) : kind === 'latency' ? 50 : 1024,
          ],
        },
      },
      axes: [
        {
          stroke: axisColor,
          grid: { stroke: gridColor },
          ticks: { stroke: gridColor },
          font: PLOT_FONT,
          // 多天范围的时间标签更长：给足间距，窄屏上才不会挤成一团。
          space: () => (hours > 1 ? 90 : 60),
          values: (_u, splits) => splits.map((v) => timeLabel(v * 1000, hours)),
        },
        {
          stroke: axisColor,
          grid: { stroke: gridColor },
          ticks: { stroke: gridColor },
          font: PLOT_FONT,
          size: 64,
          values: (_u, splits) =>
            splits.map((v) => (kind === 'latency' ? `${Math.round(v)}` : formatBps(v))),
        },
      ],
      series,
    };

    const plot = new uPlot(opts, data, host);
    plotRef.current = plot;
    const ro = new ResizeObserver(() => {
      plot.setSize({ width: host.clientWidth || 640, height: PLOT_HEIGHT });
    });
    ro.observe(host);
    return () => {
      ro.disconnect();
      plot.destroy();
      plotRef.current = null;
    };
    // 主题变化时重建实例，让 canvas 颜色与当前语义变量保持一致。
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [themeKey]);

  // 时间范围切换会改变 x 轴刻度格式，重建比改配置更稳。
  useEffect(() => {
    const host = hostRef.current;
    const plot = plotRef.current;
    if (!host || !plot) return;
    plot.axes[0].values = (_u: uPlot, splits: number[]) =>
      splits.map((v) => timeLabel(v * 1000, hours));
    plot.axes[0].space = () => (hours > 1 ? 90 : 60);
    plot.redraw();
  }, [hours]);

  useEffect(() => {
    plotRef.current?.setData(data);
  }, [data]);

  return <div className="history-plot" ref={hostRef} />;
}

interface Props {
  loggedIn: boolean;
  connected: boolean;
  rooms: CenterRoomState[];
  themeKey?: 'light' | 'dark';
}

/**
 * 房间延迟 / 流量历史。
 *
 * 数据来自客户端自己的后台采样（每 30 秒一次，保留 24 小时），不是中心的历史：
 * 中心只给当前快照。房间按实例名区分，展示名在这里映射回房间卡片。
 */
export function NetworkHistory({
  loggedIn,
  connected,
  rooms,
  themeKey = 'light',
}: Props) {
  const [hours, setHours] = useState(1);
  const [room, setRoom] = useState<string | null>(null);
  const [state, setState] = useState<CenterHistoryState | null>(null);
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const latestRequest = useRef(0);

  useEffect(() => {
    if (!loggedIn) {
      setState(null);
      return;
    }
    let alive = true;
    const load = async () => {
      const seq = ++latestRequest.current;
      setBusy(true);
      try {
        const next = await api.centerHistory(hours, room);
        if (!alive || seq !== latestRequest.current) return;
        setState(next);
        // 选中的房间在窗口内没有数据时，后端会回落到最近的房间。
        // 把下拉框拉回实际展示的房间，否则它和曲线会长期对不上。
        if (room !== null && next.room !== room) setRoom(next.room ?? null);
        setErr(null);
      } catch (e) {
        if (alive && seq === latestRequest.current) setErr(errorText(e));
      } finally {
        if (alive && seq === latestRequest.current) setBusy(false);
      }
    };
    void load();
    const timer = window.setInterval(() => {
      if (document.visibilityState === 'visible') void load();
    }, 60_000);
    const onVisible = () => {
      if (document.visibilityState === 'visible') void load();
    };
    document.addEventListener('visibilitychange', onVisible);
    return () => {
      alive = false;
      window.clearInterval(timer);
      document.removeEventListener('visibilitychange', onVisible);
    };
  }, [loggedIn, hours, room]);

  const displayName = (instance?: string | null): string => {
    if (!instance) return '—';
    return rooms.find((r) => r.network_name === instance)?.display_name ?? instance;
  };

  const selected = state?.room ?? room ?? undefined;
  const points = state?.points ?? [];
  const events = state?.events ?? [];
  const latencies = points
    .map((p) => p.latency_ms)
    .filter((v): v is number => v !== undefined && Number.isFinite(v));
  const avgLatency =
    latencies.length > 0
      ? latencies.reduce((sum, v) => sum + v, 0) / latencies.length
      : undefined;
  const currentLatency = lastDefined(points, (p) => p.latency_ms);
  const currentRx = lastDefined(points, (p) => p.rx_bps);
  const currentTx = lastDefined(points, (p) => p.tx_bps);
  const lastSample = points.at(-1)?.at_ms;

  if (!loggedIn) return null;

  return (
    <section className="card gm-card history-card gm-history-card">
      <div className="gm-history-head">
        <div className="gm-section-title">
          <span className="gm-icon-tile is-purple">
            <HearthIcon name="activity" size={21} />
          </span>
          <div>
            <h2>延迟与流量</h2>
            <p>本机每 30 秒采样一次，保留最近 24 小时；离开本页也会继续记录。</p>
          </div>
        </div>
        <div className="gm-history-controls">
          <label className="gm-history-field">
            <span>房间</span>
            <select
              value={selected ?? ''}
              onChange={(e) => setRoom(e.target.value || null)}
              disabled={!state || state.rooms.length === 0}
            >
              {(state?.rooms ?? []).map((r) => (
                <option value={r.room} key={r.room}>
                  {displayName(r.room)} ·{' '}
                  {r.samples > 0 ? `${r.samples} 点` : '无采样'}
                </option>
              ))}
            </select>
          </label>
          <div className="gm-history-range" role="group" aria-label="时间范围">
            {RANGE_OPTIONS.map((opt) => (
              <button
                key={opt.hours}
                type="button"
                aria-pressed={hours === opt.hours}
                className={hours === opt.hours ? 'is-active' : ''}
                onClick={() => setHours(opt.hours)}
              >
                {opt.label}
              </button>
            ))}
          </div>
        </div>
      </div>

      {err && (
        <div className="hearth-inline-notice is-error" role="alert">
          <span>{err}</span>
        </div>
      )}

      {!state && busy && (
        <div className="gm-empty-state gm-history-empty">
          <span className="gm-icon-tile">
            <HearthIcon name="refresh" size={20} />
          </span>
          <div>
            <strong>正在读取历史…</strong>
            <p>正在加载本机的延迟与吞吐采样。</p>
          </div>
        </div>
      )}

      {state && state.rooms.length === 0 && (
        <div className="gm-empty-state gm-history-empty">
          <span className="gm-icon-tile is-muted">
            <HearthIcon name="activity" size={20} />
          </span>
          <div>
            <strong>暂无历史数据</strong>
            <p>
              {connected
                ? '组网已连接，完成首轮采样后将在此显示数据。'
                : '连接组网后将自动开始记录。'}
            </p>
          </div>
        </div>
      )}

      {state && state.rooms.length > 0 && points.length === 0 && (
        <div className="gm-empty-state gm-history-empty">
          <span className="gm-icon-tile is-muted">
            <HearthIcon name="clock" size={20} />
          </span>
          <div>
            <strong>这个时间范围内没有采样</strong>
            <p>
              {events.length > 0
                ? '只有连接事件记录。'
                : '可以切换到更长的时间范围。'}
            </p>
          </div>
        </div>
      )}

      {points.length > 0 && (
        <>
          <div className="history-stats gm-history-stats">
            <div>
              <div className="field-label">当前延迟</div>
              <div className="history-stat-value">{formatMs(currentLatency)}</div>
            </div>
            <div>
              <div className="field-label">平均延迟</div>
              <div className="history-stat-value">{formatMs(avgLatency)}</div>
            </div>
            <div>
              <div className="field-label">最近下行</div>
              <div className="history-stat-value">{formatBps(currentRx)}</div>
            </div>
            <div>
              <div className="field-label">最近上行</div>
              <div className="history-stat-value">{formatBps(currentTx)}</div>
            </div>
            <div>
              <div className="field-label">采样</div>
              <div className="history-stat-value">{points.length} 点</div>
            </div>
          </div>

          <section className="history-section gm-history-section">
            <div className="history-section-head gm-history-section-head">
              <span>延迟</span>
              <span className="history-legend">
                <i className="history-dot history-dot-lat" aria-hidden="true" />
                用户设备平均 RTT
              </span>
            </div>
            <HistoryPlot
              points={points}
              kind="latency"
              hours={hours}
              themeKey={themeKey}
            />
          </section>

          <section className="history-section gm-history-section">
            <div className="history-section-head gm-history-section-head">
              <span>吞吐</span>
              <span className="history-legend">
                <i className="history-dot history-dot-rx" aria-hidden="true" />↓ 接收
                <i className="history-dot history-dot-tx" aria-hidden="true" />↑ 发送
              </span>
            </div>
            <HistoryPlot
              points={points}
              kind="traffic"
              hours={hours}
              themeKey={themeKey}
            />
          </section>

          <p className="gm-history-footnote">
            最后采样 {lastSample ? timeLabel(lastSample, hours) : '—'} ·{' '}
            {'曲线断口表示当时未采样、连接中断或计数回退。'}
          </p>
        </>
      )}

      {state && state.rooms.length > 0 && (
        <section className="history-section gm-history-section">
          <div className="history-section-head gm-history-section-head">
            <span id="history-events-title">连接事件</span>
            <span className="dim small">
              连接 {state.events_connected} 次 · 中断 {state.events_disconnected} 次
            </span>
          </div>
          {events.length === 0 ? (
            <p className="gm-history-footnote">这个时间范围内没有连接事件。</p>
          ) : (
            <>
              <ol
                className="history-events"
                tabIndex={0}
                aria-labelledby="history-events-title"
              >
                {[...events].reverse().map((e, i) => (
                  <li className="history-event" key={`${e.at_ms}-${e.kind}-${i}`}>
                    <span
                      className={`history-event-dot is-${e.kind}`}
                      aria-hidden="true"
                    />
                    <span className="history-event-time">
                      {timeLabel(e.at_ms, hours)}
                    </span>
                    <span className="history-event-label">
                      {e.kind === 'connected' ? '连接开始' : '连接中断'}
                    </span>
                  </li>
                ))}
              </ol>
              {state.events_truncated && (
                <p className="dim small">
                  事件较多，仅显示最近 {events.length} 条；统计数按窗口内全部事件计算。
                </p>
              )}
            </>
          )}
        </section>
      )}
    </section>
  );
}
