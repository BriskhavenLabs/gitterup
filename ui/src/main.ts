import { mount } from 'svelte'
import '@fontsource-variable/manrope'
import './style.css'
import App from './App.svelte'
const target=document.getElementById("app")!
if(new URLSearchParams(location.search).has("login")){
  import("./Login.svelte").then(({default:Login})=>mount(Login,{target}))
}else if(new URLSearchParams(location.search).has("welcome")){
  import("./Welcome.svelte").then(({default:Welcome})=>mount(Welcome,{target}))
}else{mount(App,{target})}
