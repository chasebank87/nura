<script lang="ts">
  import { CalendarDays, FileText, House, Mail, MessageCircle, Phone, Repeat, Star, Users, Video } from "@lucide/svelte";
  // The type's name always appears as text beside this.
  let { icon, color }: { icon: string; color: string } = $props();
  const shapes: Record<string, typeof Phone> = { phone: Phone, mail: Mail, users: Users, calendar: CalendarDays, repeat: Repeat, message: MessageCircle, video: Video, home: House, file: FileText, star: Star };
  const colors: Record<string, string> = { blue: "#8caaee", teal: "#81c8be", mauve: "#ca9ee6", yellow: "#e5c890", pink: "#f4b8e4", green: "#a6d189", peach: "#ef9f76", red: "#f0959a" };
  const Shape = $derived(shapes[icon] ?? Star);
</script>

<span class="icon" aria-hidden="true" style:background={colors[color] ?? colors.mauve}><Shape size={16} /></span>

<style>
  .icon { display: grid; place-items: center; flex: none; width: 34px; height: 34px; color: #232634; border-radius: 42% 58% 55% 45% / 55% 45% 58% 42%; }
</style>
