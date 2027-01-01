import { useCallback, useEffect, useRef, useState } from 'react';
import { api } from './api';
import { Disc, Key, KeyLabel, Tick } from './Objects';
import { Bar, DiskPicker, OptionsPicker, SystemPicker } from './Pickers';
import { diskContent, diskName, duration, explain, fileSize, fits, keySize } from './text';
import type { Catalogue, Disk, Failure, Iso, Progress, System } from './types';

type Screen = { at: 'home' | 'systems' | 'disks' } | { at: 'options'; iso: Iso };
type Run = { at: 'working'; progress: Progress | null; rate: number } | { at: 'done' } | { at: 'failed'; failure: Failure };

const STEPS = [['download', 'Télécharger'], ['copy', 'Copier'], ['check', 'Vérifier']] as const;
const BRANDS = [
    ['HP', 'Échap, puis F9'], ['Dell', 'F12'], ['Lenovo', 'F12'], ['Asus', 'Échap ou F8'], ['Acer', 'F12'], ['MSI', 'F11'], ['Autre', 'souvent F12, F9, F8 ou Échap'],
] as const;
const LAST: Record<System['usage'], [string, string]> = {
    windows: ['Suivez l\'installation', '« Je n\'ai pas de clé de produit » convient si le PC avait déjà Windows.'],
    live: ['Essayez, puis installez', 'Le système démarre depuis la clé, sans toucher au PC. L\'installation se lance depuis son bureau.'],
    tool: ['Utilisez le système', 'Rien à installer : tout se passe depuis la clé.'],
    xp: ['Suivez l\'installation', 'En anglais, avec votre clé de licence. Retirez la clé USB quand le PC redémarre, et rebranchez-la quand il la demande.'],
    install: ['Suivez l\'installation', 'Vérifiez bien le disque choisi avant de confirmer : il sera effacé.'],
};

export function App() {
    const [screen, setScreen] = useState<Screen>({ at: 'home' });
    const [catalogue, setCatalogue] = useState<Catalogue | null>(null);
    const [offline, setOffline] = useState(false);
    const [system, setSystem] = useState<System | null>(null);
    const [disks, setDisks] = useState<Disk[]>([]);
    const [chosen, setChosen] = useState<Disk | null>(null);
    const [run, setRun] = useState<Run | null>(null);
    const [problem, setProblem] = useState('');
    const [dropping, setDropping] = useState(false);
    const working = run?.at === 'working';
    const locked = useRef(false);
    locked.current = working;

    const load = useCallback(() => {
        setOffline(false);
        api.catalogue().then(c => c.format === 1 ? setCatalogue(c) : setOffline(true), () => setOffline(true));
    }, []);

    const openFile = useCallback(async (path: string) => {
        if (locked.current) return;
        const name = path.split(/[\\/]/).pop() ?? path;
        setScreen({ at: 'home' });
        setRun(null);
        try {
            const info = await api.inspect(path);
            if (info.kind === 'disconly') throw new Error();
            const windows = info.kind === 'windows', xp = info.kind === 'posready';
            setProblem('');
            setSystem({
                name: windows ? 'Windows' : xp ? 'Windows XP' : info.label.split(/[-_ ]/)[0] || 'Votre fichier', detail: windows ? 'Votre fichier' : xp ? 'POSReady 2009' : '',
                color: windows ? '#0067C0' : xp ? '#2C68AE' : '#3E5560', logo: windows ? 'https://getiso.2c2t.dev/logos/windows11.svg' : xp ? 'https://getiso.2c2t.dev/logos/windows7.svg' : null,
                usage: windows ? 'windows' : xp ? 'xp' : 'install', needs: info.size, origin: `${name}, ${fileSize(info.size)}`,
                source: { file: path }, choices: { old_pc: false, local_account: false, privacy: false },
            });
        } catch {
            setProblem(`« ${name} » ne peut pas démarrer depuis une clé USB, ou il est incomplet.`);
        }
    }, []);
    const pickFile = () => api.pickFile().then(path => { if (path) openFile(path); });

    useEffect(() => {
        load();
        api.disks().then(setDisks, () => {});
        let from: { step: string; at: number; done: number } | null = null;
        const stops = [
            api.onDisks(setDisks),
            api.onDrop(setDropping, openFile),
            api.onProgress(progress => {
                const now = performance.now();
                if (from?.step !== progress.step) from = { step: progress.step, at: now, done: progress.done };
                const seconds = (now - from.at) / 1000;
                const rate = seconds > 2 ? (progress.done - from.done) / seconds : 0;
                setRun(r => r?.at === 'working' ? { ...r, progress, rate } : r);
            }),
        ];
        return () => stops.forEach(s => s.then(stop => stop()));
    }, [load, openFile]);

    // The key chosen by hand as long as it is plugged in, or the only one there is.
    const keys = disks.filter(d => d.key && fits(d, system));
    const still = chosen && disks.find(d => d.id === chosen.id && d.size === chosen.size);
    const disk = working ? chosen : still && fits(still, system) ? still : keys.length === 1 ? keys[0] : null;

    async function start() {
        if (!system || !disk) return;
        setChosen(disk);
        setRun({ at: 'working', progress: null, rate: 0 });
        try {
            const path = await api.create(system.source, disk, system.choices);
            setSystem({ ...system, source: { file: path } });
            setRun({ at: 'done' });
        } catch (e) {
            const failure = (typeof e === 'object' && e && 'reason' in e ? e : { reason: 'other', detail: String(e) }) as Failure;
            setRun(failure.reason === 'cancelled' ? null : { at: 'failed', failure });
        }
    }

    const home = () => setScreen({ at: 'home' });
    const pick = (s: System) => { setSystem(s); setProblem(''); setRun(null); home(); };

    let content;
    if (screen.at === 'systems') {
        content = <SystemPicker catalogue={catalogue} error={offline} onRetry={load} onBack={home} onPick={pick} onFile={pickFile} onOptions={iso => setScreen({ at: 'options', iso })} />;
    } else if (screen.at === 'options') {
        content = <OptionsPicker iso={screen.iso} onBack={() => setScreen({ at: 'systems' })} onPick={pick} />;
    } else if (screen.at === 'disks') {
        content = <DiskPicker disks={disks} system={system} selected={disk} onBack={home} onPick={d => { setChosen(d); setRun(null); home(); }} />;
    } else if (run?.at === 'done' && system) {
        content = <Done system={system} onAgain={() => { setRun(null); setChosen(null); }} />;
    } else if (run?.at === 'working' && system && disk) {
        content = <Working system={system} disk={disk} run={run} />;
    } else {
        const failed = run?.at === 'failed' ? explain(run.failure, chosen) : null;
        content = (
            <>
                <main className="screen">
                    <header className="top"><h1>{failed ? failed.title : !system ? 'Quel système, sur quelle clé ?' : disk ? 'Tout est prêt' : 'Sur quelle clé ?'}</h1></header>
                    <div className="scene">
                        <section className="side">
                            <Disc system={system} />
                            <div className="caption">
                                {system ? <><p className="origin" title={system.origin}>{system.origin}</p><button className="link" onClick={() => setScreen({ at: 'systems' })}>Changer de système</button></>
                                    : <button className="btn" onClick={() => setScreen({ at: 'systems' })}>Choisir un système</button>}
                            </div>
                        </section>
                        <section className="side">
                            <Key empty={!disk}>{disk && keySize(disk.size)}</Key>
                            <div className="caption" aria-live="polite">
                                {disk ? <><strong>{diskName(disk)}</strong><p>{diskContent(disk)}</p>{disks.length > 1 && <button className="link" onClick={() => setScreen({ at: 'disks' })}>Changer de clé</button>}</>
                                    : disks.length ? <><strong>{keys.length > 1 ? `${keys.length} clés sont branchées` : 'Aucune clé ne convient'}</strong><button className="btn is-outline" onClick={() => setScreen({ at: 'disks' })}>{keys.length > 1 ? 'Choisir la clé' : 'Voir pourquoi'}</button></>
                                        : <><strong>Branchez une clé USB</strong><p>{system ? `${keySize(Math.max(4e9, [4, 8, 16, 32, 64, 128].find(g => g * 0.93e9 > system.needs)! * 1e9))} ou plus.` : '8 Go ou plus pour la plupart des systèmes.'} Elle apparaîtra ici toute seule.</p></>}
                            </div>
                        </section>
                    </div>
                </main>
                {problem ? <Bar line="Ce fichier ne convient pas" detail={problem}><button className="btn is-outline" onClick={pickFile}>Ouvrir un autre fichier</button></Bar>
                    : failed ? <Bar line={failed.line} detail={failed.detail}><button className="btn" disabled={!disk} onClick={start}>Recommencer</button></Bar>
                        : system && disk ? <Bar line={`${disk.key ? 'La clé' : 'Le disque'} ${diskName(disk)} va être effacé${disk.key ? 'e' : ''}`} detail={`${system.usage === 'xp' ? 'Windows XP demande un PC ancien, avec BIOS et USB 2. ' : ''}Copiez d'abord ailleurs les fichiers que vous voulez garder.`}><button className="btn" onClick={start}>Effacer et créer la clé</button></Bar>
                            : <Bar detail="Vous avez déjà un fichier ISO ? Déposez-le dans cette fenêtre."><button className="btn is-outline" onClick={pickFile}>Ouvrir un fichier</button></Bar>}
            </>
        );
    }
    return <div className="app">{content}{dropping && !working && <div className="drop"><strong>Déposez le fichier ISO ici</strong></div>}</div>;
}

function Working({ system, disk, run }: { system: System; disk: Disk; run: Extract<Run, { at: 'working' }> }) {
    const [stopping, setStopping] = useState(false);
    const [closing, setClosing] = useState(false);
    useEffect(() => {
        const stop = api.onClosing(() => setClosing(true));
        return () => { stop.then(s => s()); };
    }, []);
    const { progress, rate } = run;
    const step = progress?.step ?? ('file' in system.source ? 'open' : 'download');
    const part = progress?.total ? progress.done / progress.total : 0;
    const percent = `${Math.floor(part * 100)} %`;
    const amount = progress?.total ? `${fileSize(progress.done)} sur ${fileSize(progress.total)}${rate ? `, à ${Math.round(rate / 1e6)} Mo/s` : ''}` : '';
    const left = progress && rate ? duration((progress.total - progress.done) / rate) : '';
    const steps = STEPS.filter(([id]) => id !== 'download' || !('file' in system.source));
    const current = step === 'open' ? 'copy' : step;
    const joined = step === 'copy' || step === 'check';
    const title = { download: `Téléchargement ${/^[AEIOUYÉH]/i.test(system.name) ? 'd\'' : 'de '}${system.name}`, open: 'Ouverture de la clé', copy: 'Copie sur la clé', check: 'Vérification de la clé' }[step];
    return (
        <>
            <main className="screen">
                <header className="top"><h1 aria-live="polite">{title}</h1></header>
                <div className={`scene ${joined ? 'is-joined' : ''}`}>
                    <section className="side">
                        <Disc system={system} progress={step === 'download' ? part : undefined} />
                        <div className="caption">{step === 'download' && <><strong>{percent}</strong><p>{amount}</p></>}</div>
                    </section>
                    <section className="side">
                        <Key system={system} filled={joined ? part : 0} checking={step === 'check'}>{joined ? <span className="percent">{percent}</span> : keySize(disk.size)}</Key>
                        <div className="caption">
                            {joined ? <><strong>{amount}</strong><p>Ne débranchez pas la clé.</p></>
                                : <><strong>{diskName(disk)}</strong><p>{step === 'open' ? 'Votre ordinateur peut demander votre mot de passe.' : 'Pas encore effacée.'}</p></>}
                        </div>
                    </section>
                </div>
                <progress className="sr-only" value={part} aria-label={title} />
            </main>
            {closing ? (
                <Bar line="Fermer BootISO maintenant ?" detail={joined ? 'La clé n\'est pas terminée : il faudra la recommencer.' : 'La clé n\'est pas faite, mais elle n\'a pas été effacée.'}>
                    <button className="btn is-outline" disabled={stopping} onClick={() => { setStopping(true); api.quit(); }}>{stopping ? 'Arrêt...' : 'Arrêter et fermer'}</button>
                    <button className="btn" autoFocus disabled={stopping} onClick={() => setClosing(false)}>Continuer</button>
                </Bar>
            ) : <footer className="bar">
                <div className="bar-text">
                    <ol className="steps">{steps.map(([id, name], i) => {
                        const at = steps.findIndex(([s]) => s === current);
                        return <li key={id} aria-current={i === at ? 'step' : undefined}>{i < at && <Tick />}{name}</li>;
                    })}</ol>
                    <p>{left || 'Calcul du temps restant...'}{step === 'download' && ' Vous pouvez continuer à utiliser l\'ordinateur.'}</p>
                </div>
                <button className="btn is-outline" disabled={stopping} onClick={() => { setStopping(true); api.cancel(); }}>{stopping ? 'Arrêt...' : 'Arrêter'}</button>
            </footer>}
        </>
    );
}

function Done({ system, onAgain }: { system: System; onAgain: () => void }) {
    const [brand, setBrand] = useState(0);
    const [last, lastText] = LAST[system.usage];
    return (
        <>
            <main className="screen">
                <header className="top"><h1 role="status">La clé {system.name} est prête</h1></header>
                <div className="done">
                    <section className="side"><Key system={system} filled={1}><KeyLabel system={system} /></Key><p>Vérifiée. Vous pouvez la débrancher.</p></section>
                    <ol className="guide">
                        <li><strong>{system.usage === 'live' || system.usage === 'tool' ? 'Branchez-la sur le PC à démarrer' : 'Branchez-la sur le PC à installer'}</strong><p>{system.usage === 'xp' ? 'PC éteint, sur une prise USB 2 : Windows XP ne connaît pas l\'USB 3, à l\'intérieur bleu.' : 'PC éteint, directement sur une de ses prises USB.'}</p></li>
                        <li>
                            <strong>Allumez-le en tapotant la touche de démarrage</strong>
                            <p>{BRANDS[brand][0] === 'Autre' ? 'Elle dépend du PC : ' : `Pour un PC ${BRANDS[brand][0]}, c'est `}<b>{BRANDS[brand][1]}</b>.</p>
                            <div className="brands" role="group" aria-label="Marque du PC">{BRANDS.map(([name], i) => <button key={name} aria-pressed={i === brand} onClick={() => setBrand(i)}>{name}</button>)}</div>
                        </li>
                        <li><strong>{last}</strong><p>{lastText}</p></li>
                    </ol>
                </div>
            </main>
            <Bar detail="Le fichier reste sur votre ordinateur pour une prochaine fois.">
                <button className="btn is-outline" onClick={() => api.close()}>Fermer</button>
                <button className="btn" onClick={onAgain}>Créer une autre clé</button>
            </Bar>
        </>
    );
}
