<script setup lang="ts">
import { useData, withBase } from 'vitepress'
import Landing from './Landing.vue'
import DocsPage from './DocsPage.vue'
import Shell from './Shell.vue'
import Playground from './Playground.vue'
import ChangelogPage from './ChangelogPage.vue'

const { frontmatter, page } = useData()
</script>

<template>
  <Shell v-if="page.isNotFound">
    <h1 class="notfound">Page not found</h1>
    <p><a :href="withBase('/')">Back to the home page</a></p>
  </Shell>
  <Shell v-else-if="frontmatter.layout === 'playground'" wide>
    <Playground />
  </Shell>
  <Landing v-else-if="frontmatter.layout === 'landing'" />
  <ChangelogPage v-else-if="frontmatter.layout === 'changelog'" />
  <DocsPage v-else />
</template>
