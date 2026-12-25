<script lang="ts">
  let {running=false,passed=false}:{running?:boolean;passed?:boolean}=$props()
</script>

<svg class={{running}} viewBox="0 0 350 250" aria-hidden="true">
  <defs>
    <linearGradient id="edge"><stop stop-color="#b6b8b5"/><stop offset=".48" stop-color="#e4e5e1"/><stop offset=".55" stop-color="#caccce"/><stop offset="1" stop-color="#919795"/></linearGradient>
    <linearGradient id="case" x2="1" y2="1"><stop stop-color="white"/><stop offset="1" stop-color="#dcdfdd"/></linearGradient>
    <linearGradient id="orange"><stop stop-color="#ffac59"/><stop offset="1" stop-color="#fe551e"/></linearGradient>
    <pattern id="vents" width="5" height="5" patternUnits="userSpaceOnUse"><circle cx="2" cy="2" r="1.45" fill="#3f4947"/></pattern>
    <filter id="shadow" x="-50%" y="-80%" height="270%" width="220%"><feGaussianBlur stdDeviation="7"/></filter>
    <path id="lid" d="M71 118 Q57 111 71 104 L163 59 Q175 53 187 59 L279 104 Q293 111 279 118 L187 163 Q175 169 163 163Z"/>
  </defs>
  <g stroke="#c9cdc7" fill="none" stroke-dasharray="3 4">
    <path d="M2 65 348 232M2 232 348 65M10 155 172 235 345 151M22 126 174 50 330 126"/>
    <ellipse cx="175" cy="145" rx="166" ry="82"/>
  </g>
  <use href="#lid" y="52" fill="#1f2b29" opacity=".27" filter="url(#shadow)"/>
  <use href="#lid" y="45" fill="#25312e"/>
  <path fill="url(#edge)" d="M64 111V146Q64 151 71 154L163 199Q175 205 187 199L279 154Q286 151 286 146V111Z"/>
  <path fill="url(#vents)" d="M197 171 274 133V148L197 186Z"/>
  <path d="m81 139 26 13" stroke="#26302e" stroke-width="5" stroke-linecap="round"/>
  <circle cx="152" cy="178" r="4" fill={passed||running?'#00835b':'#fff'}/>
  <use href="#lid" fill="url(#case)" stroke="white"/>
  <g class="chip">
    <use href="#lid" transform="translate(175 98) scale(.58) translate(-175 -111)" fill="#9f3615" opacity=".22" filter="url(#shadow)"/>
    <g transform="translate(175 87) scale(.58) translate(-175 -111)">
      <use href="#lid" y="10" fill="#c03d16"/>
      <use href="#lid" fill="url(#orange)" stroke="#ffbc84" stroke-width="2"/>
      <path d="M130 112 175 90 220 112 201 121 186 114V134L164 134V114L149 121Z" fill="white"/>
    </g>
  </g>
</svg>
<style>
  svg{display:block;width:100%;max-width:390px}
  .running .chip{animation:lift 1.6s ease-in-out infinite alternate}
  @keyframes lift {to{transform:translateY(-15px)}}
  @media(prefers-reduced-motion:reduce){.running .chip{animation:none}}
</style>
