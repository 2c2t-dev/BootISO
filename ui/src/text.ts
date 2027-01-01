import type { Disk, Failure, System } from './types';

const number = (value: number, digits: number) => value.toLocaleString('fr-FR', { maximumFractionDigits: digits });

/** Size of a file, counted like the catalogue and the publishers do (1 Go = 1024³). */
export const fileSize = (bytes: number) => bytes >= 2 ** 30 ? `${number(bytes / 2 ** 30, 2)} Go` : `${number(bytes / 2 ** 20, 0)} Mo`;

/** Size of a key, as printed on it (1 Go = 1000³). */
export const keySize = (bytes: number) => bytes >= 1e12 ? `${number(bytes / 1e12, 1)} To` : `${number(Math.max(1, Math.round(bytes / 1e9)), 0)} Go`;

/** "7,21 Go" back to bytes. */
export function parseSize(text: string | null): number {
    const found = text?.match(/^([\d,.]+) ([KMGT])o$/);
    return found ? parseFloat(found[1].replace(',', '.')) * 1024 ** ('KMGT'.indexOf(found[2]) + 1) : 0;
}

export function duration(seconds: number): string {
    if (seconds < 50) return 'Moins d\'une minute.';
    const minutes = Math.round(seconds / 60);
    return minutes < 60 ? `Environ ${minutes} min.` : `Environ ${Math.floor(minutes / 60)} h ${String(minutes % 60).padStart(2, '0')}.`;
}

export const diskName = (disk: Disk) => disk.name || (disk.key ? 'Clé USB sans nom' : 'Disque sans nom');

export function diskContent(disk: Disk): string {
    const names = disk.volumes.map(v => `« ${v} »`).join(', ');
    const used = disk.used !== null && disk.used > 1e8 ? `${fileSize(disk.used)} de fichiers dessus` : '';
    return [used, names && (used ? names : `Nommée ${names}`)].filter(Boolean).join(', ') || 'Aucun nom, contenu inconnu';
}

/** Room for a system: its file, plus what surrounds it on the key. */
export const fits = (disk: Disk, system: System | null) => disk.size >= (system?.needs ?? 0) + 6e7;

export function explain(failure: Failure, disk: Disk | null): { title: string; line: string; detail: string } {
    const name = disk ? diskName(disk) : 'la clé';
    const unusable = 'La clé n\'est pas utilisable en l\'état : il faut recommencer la copie.';
    switch (failure.reason) {
        case 'denied': return { title: 'La clé n\'a pas été ouverte', line: 'L\'autorisation a été refusée', detail: 'Rien n\'a été effacé. Recommencez et acceptez la demande de votre ordinateur.' };
        case 'busy': return { title: 'La clé est occupée', line: 'Un autre programme utilise la clé', detail: 'Rien n\'a été effacé. Fermez les fichiers et les dossiers ouverts sur la clé.' };
        case 'unplugged': return { title: 'La clé a été débranchée', line: `Rebranchez ${name}`, detail: `${unusable} Si elle se coupe encore, essayez une autre prise USB.` };
        case 'too_small': return { title: 'La clé est trop petite', line: `Il faut une clé de ${keySize(Math.ceil((failure.needed ?? 0) / 1e9) * 1e9)} ou plus`, detail: 'Rien n\'a été effacé.' };
        case 'bad_key': return { title: 'La clé est défectueuse', line: 'Elle ne rend pas ce qui a été écrit dessus', detail: 'Prenez-en une autre. Une clé plus petite qu\'annoncé fait la même chose : c\'est fréquent avec les contrefaçons.' };
        case 'bad_image': return { title: 'Le fichier est abîmé', line: 'Le fichier ISO est incomplet ou illisible', detail: 'La clé n\'a pas été effacée. Téléchargez le fichier à nouveau.' };
        case 'network': return { title: 'Le téléchargement s\'est arrêté', line: 'Le serveur ne répond plus', detail: 'La clé n\'a pas été effacée. Vérifiez votre connexion : le téléchargement reprendra où il en était.' };
        default: return { title: 'La clé n\'est pas prête', line: 'Quelque chose a empêché la copie', detail: failure.detail ?? '' };
    }
}
