import { searchableFileTypes } from './file-types';

const extensions = new Set([
  ...searchableFileTypes.filter(({ id }) => id === 'images' || id === 'video').flatMap(({ extensions }) => extensions),
  'pdf', 'docx', 'xlsx', 'pptx', 'odt', 'ods', 'odp',
  'mp4', 'm4v', 'mov', 'webm', 'mkv', 'avi', 'ogv', 'mpeg', 'mpg', 'ts'
]);

export function showsFacesTab(name: string): boolean {
  const dot = name.lastIndexOf('.');
  return dot >= 0 && extensions.has(name.slice(dot + 1).toLowerCase());
}
