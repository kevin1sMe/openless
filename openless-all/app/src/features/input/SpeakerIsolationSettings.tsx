import { useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';

type Config = { enabled: boolean; threshold: number };
type Status = { config: Config; enrolled: boolean; assetsPresent: boolean };

export function SpeakerIsolationSettings({ stable }: { stable: boolean }) {
  const [info, setInfo] = useState<Status>();
  const [threshold, setThreshold] = useState('0.50');
  const [busy, setBusy] = useState('');
  const [error, setError] = useState('');
  const [confirmDelete, setConfirmDelete] = useState(false);
  useEffect(() => {
    let live = true;
    invoke<Status>('speaker_gate_status').then((status) => {
      if (live) {
        setInfo(status);
        setThreshold(String(status.config.threshold));
      }
    }).catch((e) => { if (live) setError(String(e)); });
    return () => { live = false; };
  }, []);

  const action = async (message: string, command: string, args?: { config: Config }) => {
    setBusy(message);
    setError('');
    try {
      const next = await invoke<Status>(command, args);
      setInfo(next);
      setThreshold(String(next.config.threshold));
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy('');
    }
  };
  const parsed = Number(threshold);
  const valid = Number.isFinite(parsed) && parsed >= 0.1 && parsed <= 0.95;
  return (
    <section style={{ padding: '12px 0' }} aria-label="个人声纹隔离">
      <strong>个人声纹隔离（实验版）</strong>
      <p>仅用于普通麦克风听写。开启「稳定模式」后，松开快捷键才验证并转写；未通过时不转写。</p>
      <p>在安静环境用系统默认麦克风连续读约 15 秒。录入只保存在本机。听写和润色仍遵从你选用的服务。</p>
      {info && (
        <>
          <p>{info.enrolled ? '已录入' : '未录入'} · {info.config.enabled ? '隔离已开启' : '隔离已关闭'}
            {!info.assetsPresent && ' · 缺少本地模型或辅助程序'}</p>
          {info.config.enabled && !stable && <p role="alert">稳定模式未开启，普通听写会被拦截。</p>}
          <div style={{ display: 'flex', flexWrap: 'wrap', gap: 8 }}>
            <button type="button" disabled={!!busy || !info.assetsPresent} onClick={() =>
              void action('正在录音，请连续讲话约 15 秒…', 'speaker_gate_record_profile')}>
              {info.enrolled ? '重新录入' : '开始录入'}
            </button>
            {info.enrolled && !confirmDelete && <button type="button" disabled={!!busy}
              onClick={() => setConfirmDelete(true)}>删除声纹</button>}
            {confirmDelete && <>
              <button type="button" disabled={!!busy} onClick={() => {
                setConfirmDelete(false);
                void action('删除中…', 'speaker_gate_delete');
              }}>确认删除</button>
              <button type="button" disabled={!!busy} onClick={() => setConfirmDelete(false)}>取消</button>
            </>}
            <button type="button" disabled={!!busy ||
              (!info.config.enabled && (!info.enrolled || !info.assetsPresent || !stable))}
              onClick={() => void action('保存中…', 'speaker_gate_configure', {
                config: { ...info.config, enabled: !info.config.enabled },
              })}>
              {info.config.enabled ? '关闭隔离' : '启用隔离'}
            </button>
          </div>
          <div style={{ marginTop: 8 }}>
            <label>匹配阈值{' '}
              <input type="number" min="0.10" max="0.95" step="0.01" value={threshold} disabled={!!busy}
                onChange={(event) => setThreshold(event.target.value)} />
            </label>{' '}
            <button type="button" disabled={!!busy || !valid || parsed === info.config.threshold}
              onClick={() => void action('保存中…', 'speaker_gate_configure', {
                config: { ...info.config, threshold: parsed },
              })}>保存阈值</button>
          </div>
        </>
      )}
      <p role="status" aria-live="polite">{busy}</p>
      {error && <p role="alert">{error}</p>}
    </section>
  );
}
