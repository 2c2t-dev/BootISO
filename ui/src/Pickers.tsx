import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { api } from './api';
import { Back, Badge, Next } from './Objects';
import { diskContent, diskName, fits, keySize, parseSize } from './text';
import type { Catalogue, Choices, Disk, Iso, IsoFile, System } from './types';

/** Made for a disc, and the site says so: this application knows how to put it on a key. */
const POSREADY = 'windows-xp-posready-2009';
const NO_CHOICES: Choices = { old_pc: false, local_account: false, privacy: false };

function Header({ title, onBack, children }: { title: string; onBack: () => void; children?: ReactNode }) {
    const heading = useRef<HTMLHeadingElement>(null);
    useEffect(() => heading.current?.focus(), []);
    return (
        <header className="top">
            <button className="back" onClick={onBack} aria-label="Retour"><Back /></button>
            <h1 ref={heading} tabIndex={-1}>{title}</h1>
            {children}
        </header>
    );
}

export function Bar({ line, detail, children }: { line?: ReactNode; detail?: ReactNode; children?: ReactNode }) {
    return (
        <footer className="bar">
            <div className="bar-text">{line && <strong>{line}</strong>}{detail && <p>{detail}</p>}</div>
            {children}
        </footer>
    );
}

/** The system built from a file of the catalogue. */
function systemOf(iso: Iso, file: IsoFile, choices: Choices): System {
    // "Linux Mint Xfce", 27: the short name in large letters, the rest under it.
    const [, name, flavor] = iso.name.match(/^(.+?)((?: (?:Desktop|LTS|Cinnamon|Xfce|Workstation|KDE|GNOME|\(.+\)))*)$/)!;
    return {
        name,
        detail: file.edition?.replace(/ \w+$/, '') ?? [iso.version, flavor.replace(/[()]/g, '').trim()].filter(Boolean).join(', '),
        color: iso.color,
        logo: iso.logo,
        usage: iso.key === POSREADY ? 'xp' : iso.usage,
        needs: parseSize(file.size),
        origin: [file.language && `En ${file.language.toLowerCase()}`, `${file.size ?? 'Fichier'} à télécharger`].filter(Boolean).join(', '),
        source: { download: { urls: file.urls, sha256: file.sha256, name: iso.key ?? 'systeme' } },
        choices,
    };
}

const needsOptions = (iso: Iso) => iso.files.length > 1 || iso.windows;

export function SystemPicker({ catalogue, error, onRetry, onBack, onPick, onOptions, onFile }: {
    catalogue: Catalogue | null; error: boolean; onRetry: () => void; onBack: () => void;
    onPick: (system: System) => void; onOptions: (iso: Iso) => void; onFile: () => void;
}) {
    const [group, setGroup] = useState('advice');
    const [search, setSearch] = useState('');
    const list = useRef<HTMLUListElement>(null);
    const byId = useMemo(() => new Map(catalogue?.isos.map(i => [i.id, i])), [catalogue]);
    useEffect(() => { list.current?.scrollTo(0, 0); }, [group, search]);

    const plain = (text: string) => text.normalize('NFD').replace(/\p{M}/gu, '').toLowerCase();
    const words = plain(search).split(/\s+/).filter(Boolean);
    const rows: { iso: Iso; title: string; text: string }[] = !catalogue ? [] : words.length
        ? catalogue.isos.filter(i => words.every(w => plain(`${i.name} ${i.version} ${i.description}`).includes(w))).map(iso => ({ iso, title: iso.name, text: iso.description ?? '' }))
        : group === 'advice'
            ? catalogue.needs.flatMap(n => { const iso = byId.get(n.iso); return iso ? [{ iso, title: n.title, text: `${iso.name}. ${n.why.split(/(?<=[.!?]) /)[0]}` }] : []; })
            : (catalogue.groups.find(g => g.id === group)?.isos ?? []).flatMap(id => { const iso = byId.get(id); return iso ? [{ iso, title: iso.name, text: iso.description ?? '' }] : []; });
    const note = !words.length && catalogue?.groups.find(g => g.id === group)?.note;

    return (
        <>
            <main className="screen">
                <Header title="Quel système ?" onBack={onBack}>
                    <input type="search" value={search} onChange={e => setSearch(e.target.value)} placeholder="Ubuntu, Windows 11, Kali..." aria-label="Chercher un système" />
                </Header>
                {error ? (
                    <div className="empty">
                        <p><strong>Le catalogue GetISO ne répond pas.</strong></p>
                        <p>Vérifiez votre connexion, ou prenez un fichier ISO que vous avez déjà.</p>
                        <button className="btn is-outline" onClick={onRetry}>Réessayer</button>
                    </div>
                ) : (
                    <div className="browse">
                        <nav aria-label="Familles de systèmes">
                            {[{ id: 'advice', title: 'Conseillés' }, ...(catalogue?.groups ?? [])].map(g => (
                                <button key={g.id} aria-current={!words.length && group === g.id} onClick={() => { setGroup(g.id); setSearch(''); }}>{g.title}</button>
                            ))}
                        </nav>
                        <ul ref={list} className="rows">
                            {note && <li className="notice">{note}</li>}
                            {rows.map(({ iso, title, text }) => {
                                const file = iso.files[0];
                                const note = iso.key === POSREADY ? null : iso.note;
                                const blocked = Boolean(note) || !file;
                                return (
                                    <li key={title + iso.id}>
                                        <button className="row" disabled={blocked} onClick={() => needsOptions(iso) ? onOptions(iso) : onPick(systemOf(iso, file, NO_CHOICES))}>
                                            <Badge system={iso} />
                                            <span className="row-text"><strong>{title}</strong><span>{blocked ? note ?? 'Indisponible pour le moment.' : text}</span></span>
                                            <span className="row-size">{file?.size}</span>
                                            <Next />
                                        </button>
                                    </li>
                                );
                            })}
                            {catalogue && !rows.length && <li className="empty"><p>Aucun système ne correspond à « {search} ».</p></li>}
                            {!catalogue && <li className="empty"><p role="status">Chargement du catalogue...</p></li>}
                        </ul>
                    </div>
                )}
            </main>
            <Bar detail="Vous avez déjà un fichier ISO ? Déposez-le dans cette fenêtre.">
                <button className="btn is-outline" onClick={onFile}>Ouvrir un fichier</button>
            </Bar>
        </>
    );
}

function Option({ type, name, checked, onChange, title, text }: { type: 'radio' | 'checkbox'; name: string; checked: boolean; onChange: (on: boolean) => void; title: string; text?: string }) {
    return (
        <label className="option">
            <input type={type} name={name} checked={checked} onChange={e => onChange(e.target.checked)} />
            <span><strong>{title}</strong>{text && <span>{text}</span>}</span>
        </label>
    );
}

const editionText = (file: IsoFile) => file.page
    ? 'À prendre sur la page de Microsoft, puis à déposer ici.'
    : file.trial ? 'Version d\'essai, limitée dans le temps.' : 'Le choix habituel. Votre licence se réactive seule.';

export function OptionsPicker({ iso, onBack, onPick }: { iso: Iso; onBack: () => void; onPick: (system: System) => void }) {
    const [wanted, setWanted] = useState<Pick<IsoFile, 'edition' | 'language' | 'arch'>>({ edition: iso.files[0].edition, language: iso.files[0].language, arch: iso.files[0].arch });
    const [choices, setChoices] = useState(NO_CHOICES);
    const values = (list: IsoFile[], key: 'edition' | 'language' | 'arch') => [...new Set(list.map(f => f[key]))];

    // Each choice narrows the next one: a language may not exist in every edition.
    let left = iso.files;
    const groups = ([['edition', 'Édition'], ['language', 'Langue'], ['arch', 'Processeur']] as const).map(([key, title]) => {
        const offered = left;
        const kept = left.filter(f => f[key] === wanted[key]);
        left = kept.length ? kept : left.filter(f => f[key] === left[0][key]);
        return { key, title, offered: values(offered, key), examples: offered };
    });
    const file = left[0];
    // Only Windows 10 and 11 for home and office PCs ask these questions.
    const helps = iso.key === 'windows-11' || iso.key === 'windows-10' || iso.key === 'windows-11-ltsc-eval';

    return (
        <>
            <main className="screen">
                <Header title={`Quel ${iso.name} ?`} onBack={onBack} />
                <div className="options">
                    <div>
                        {groups.map(({ key, title, offered, examples }) => offered.length > 1 || (offered[0] && key === 'edition') ? (
                            <fieldset key={key} className={key === 'edition' ? '' : 'is-row'}>
                                <legend>{title}</legend>
                                {offered.map(value => (
                                    <Option key={value} type="radio" name={key} checked={file[key] === value} title={value ?? 'Autre'}
                                        text={key === 'edition' ? editionText(examples.find(f => f.edition === value)!) : undefined}
                                        onChange={() => setWanted({ ...wanted, [key]: value })} />
                                ))}
                            </fieldset>
                        ) : null)}
                    </div>
                    <div>
                        {helps && !file.page && (
                            <fieldset>
                                <legend>Pour vous faciliter l'installation</legend>
                                {iso.key !== 'windows-10' && <Option type="checkbox" name="old_pc" checked={choices.old_pc} onChange={old_pc => setChoices({ ...choices, old_pc })}
                                    title="Accepter un PC trop ancien" text="Pour un PC que Windows 11 refuse (pas de TPM 2.0)." />}
                                <Option type="checkbox" name="local" checked={choices.local_account} onChange={local_account => setChoices({ ...choices, local_account })}
                                    title="Permettre un compte sans Microsoft" text="Un simple nom suffit, sans adresse e-mail." />
                                <Option type="checkbox" name="privacy" checked={choices.privacy} onChange={privacy => setChoices({ ...choices, privacy })}
                                    title="Refuser la collecte de données" text="Répond « non » aux questions facultatives." />
                            </fieldset>
                        )}
                        {iso.warning && <p className="notice">{iso.warning}</p>}
                    </div>
                </div>
            </main>
            <Bar line={[iso.name, file.edition].filter(Boolean).join(', ')} detail={file.page ? 'La page de Microsoft s\'ouvre dans votre navigateur.' : systemOf(iso, file, choices).origin}>
                {file.page
                    ? <button className="btn" onClick={() => api.openUrl(file.page!)}>Ouvrir la page</button>
                    : <button className="btn" onClick={() => onPick(systemOf(iso, file, choices))}>Choisir ce système</button>}
            </Bar>
        </>
    );
}

export function DiskPicker({ disks, system, selected, onBack, onPick }: { disks: Disk[]; system: System | null; selected: Disk | null; onBack: () => void; onPick: (disk: Disk) => void }) {
    const [all, setAll] = useState(false);
    const [id, setId] = useState(selected?.id);
    const shown = disks.filter(d => d.key || all);
    const hidden = disks.length - shown.length;
    const disk = shown.find(d => d.id === id && fits(d, system));
    return (
        <>
            <main className="screen">
                <Header title="Quelle clé ?" onBack={onBack} />
                <fieldset className="keys">
                    <legend className="sr-only">Clés branchées</legend>
                    {shown.map(d => (
                        <label key={d.id} className="option">
                            <input type="radio" name="disk" checked={disk?.id === d.id} disabled={!fits(d, system)} onChange={() => setId(d.id)} />
                            <span><strong>{diskName(d)}, {keySize(d.size)}</strong><span>{!fits(d, system) ? `Trop petite pour ${system?.name}.` : d.key ? diskContent(d) : `Disque externe. ${diskContent(d)}`}</span></span>
                        </label>
                    ))}
                    {!shown.length && <p>Aucune clé USB n'est branchée.</p>}
                </fieldset>
                {hidden > 0 && (
                    <p className="hidden-disks">{hidden === 1 ? 'Un disque externe est aussi branché. Il est caché' : `${hidden} disques externes sont aussi branchés. Ils sont cachés`} pour éviter un accident. <button className="link" onClick={() => setAll(true)}>Afficher quand même</button></p>
                )}
            </main>
            <Bar line={disk && `${diskName(disk)}, ${keySize(disk.size)}`} detail={disk ? 'Rien n\'est effacé pour l\'instant.' : 'Choisissez une clé dans la liste.'}>
                <button className="btn" disabled={!disk} onClick={() => onPick(disk!)}>Choisir cette clé</button>
            </Bar>
        </>
    );
}
