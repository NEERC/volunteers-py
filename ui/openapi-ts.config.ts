import { defineConfig } from '@hey-api/openapi-ts';

export default defineConfig({
  input: '../rust/openapi.json',
  output: 'src/client',
  plugins: ['@hey-api/client-axios'],
  base: '/api/v1'
});
