export const searchableFileTypes = [
  { id: 'documents', label: 'Docs', extensions: 'pdf doc docx odt rtf txt md xls xlsx ods csv tsv ppt pptx odp'.split(' ') },
  { id: 'images', label: 'Images', extensions: 'avif bmp gif heic heif ico jpeg jpg jxl png svg tif tiff webp'.split(' ') },
  { id: 'audio', label: 'Audio', extensions: 'aac aiff flac m4a mp3 oga ogg opus wav'.split(' ') },
  { id: 'video', label: 'Video', extensions: 'avi m4v mkv mov mp4 mpeg mpg ogv webm'.split(' ') },
  { id: 'code', label: 'Code', extensions: 'c cpp cs css go h html java js json jsx kotlin kt mjs php py rb rs sh sql svelte swift toml ts tsx xml yaml yml'.split(' ') }
] as const;

const typesByExtension = new Map(searchableFileTypes.flatMap(({ id, label, extensions }) =>
  extensions.map((extension) => [extension, id === 'documents' ? 'Documents' : label] as const)));
const archives = new Set('7z bz2 gz rar tar tgz xz zip'.split(' '));

export function fileType(extension: string): string {
  return archives.has(extension) ? 'Archives' : typesByExtension.get(extension) ?? 'Other';
}
