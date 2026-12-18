<!-- Marks a screen that is not built yet, and says which task in docs/UI-PLAN.md builds it. -->
<script lang="ts">
  let { task, what }: { task: number; what: string } = $props();
</script>

<div class="empty small">{what} is not built yet (task {task} in the plan).</div>
