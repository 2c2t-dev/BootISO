import { useState, type CSSProperties, type ReactNode } from 'react';
import type { System } from './types';

const colored = (color: string) => ({ '--system': color }) as CSSProperties;

/** Logo of a system, in white. Without a network, its first letter. */
function Logo({ system }: { system: { name: string; logo: string | null } }) {
    const [lost, setLost] = useState(false);
    if (!system.logo || lost) return <span className="logo-letter" aria-hidden="true">{system.name[0]}</span>;
    return <img src={system.logo} alt="" onError={() => setLost(true)} />;
}

export function Badge({ system }: { system: { name: string; logo: string | null; color: string } }) {
    return <span className="badge" style={colored(system.color)}><Logo system={system} /></span>;
}

/** The chosen system, as a printed disc. `progress` from 0 to 1 draws the ring of the download. */
export function Disc({ system, progress }: { system: System | null; progress?: number }) {
    if (!system) return <div className="disc is-empty" aria-hidden="true"><div className="disc-hole" /></div>;
    return (
        <div className="disc" style={colored(system.color)}>
            {progress !== undefined && (
                <svg className="ring" viewBox="0 0 296 296" aria-hidden="true">
                    <circle cx="148" cy="148" r="145" />
                    <circle cx="148" cy="148" r="145" pathLength="1" strokeDasharray={`${progress} 1`} className="ring-done" />
                </svg>
            )}
            <div className="disc-face" key={system.name + system.detail}>
                <div className="disc-logo"><Logo system={system} /></div>
                <div className="disc-hub" />
                <div className="disc-text"><strong>{system.name}</strong><span>{system.detail}</span></div>
            </div>
        </div>
    );
}

/** The key. `filled` from 0 to 1: how much of it has taken the colour of the system. */
export function Key({ system, filled, checking, empty, children }: {
    system?: System | null; filled?: number; checking?: boolean; empty?: boolean; children?: ReactNode;
}) {
    return (
        <div className={`key ${empty ? 'is-empty' : ''} ${checking ? 'is-checking' : ''}`} style={system ? colored(system.color) : undefined}>
            <div className="key-plug"><i /><i /></div>
            <div className="key-body">
                {filled !== undefined && <div className="key-fill" style={{ transform: `scaleX(${filled})` }} />}
                <div className="key-text">{children}</div>
                {!empty && <div className="key-hole" />}
            </div>
        </div>
    );
}

export function KeyLabel({ system }: { system: System }) {
    return <><span className="key-logo"><Logo system={system} /></span><span>{system.name}</span></>;
}

export const Back = () => <svg width="22" height="18" viewBox="0 0 22 18" aria-hidden="true"><path d="M9 1 1 9l8 8M1 9h20" /></svg>;
export const Next = () => <svg width="8" height="14" viewBox="0 0 8 14" aria-hidden="true"><path d="m1 1 6 6-6 6" /></svg>;
export const Tick = () => <svg width="15" height="12" viewBox="0 0 15 12" aria-hidden="true"><path d="m1 6 4.5 4.5L14 1" /></svg>;
