// The gate for the TypeScript in this repository: beside the compiler's strict checks,
// nothing may switch the checking off.
import { defineConfig } from 'eslint/config';
import tseslint from 'typescript-eslint';

export default defineConfig(
  { ignores: ['node_modules/', 'src-tauri/target/', 'src-tauri/gen/', 'docs/'] },
  {
    files: ['**/*.ts', '**/*.mts'],
    extends: [tseslint.configs.strictTypeChecked],
    languageOptions: { parserOptions: { project: ['./tsconfig.json', './tsconfig.node.json'], tsconfigRootDir: import.meta.dirname } },
    linterOptions: { reportUnusedDisableDirectives: 'error', noInlineConfig: true },
    rules: {
      // no `any`, said or implied
      '@typescript-eslint/no-explicit-any': 'error',
      // no switching a line's checking off
      '@typescript-eslint/ban-ts-comment': ['error', { 'ts-ignore': true, 'ts-expect-error': true, 'ts-nocheck': true, 'ts-check': false }],
      // no `!`: a value that may be missing is checked
      '@typescript-eslint/no-non-null-assertion': 'error',
      // no `as`: what comes from outside is read by a function that checks it
      '@typescript-eslint/consistent-type-assertions': ['error', { assertionStyle: 'never' }],
    },
  },
);
